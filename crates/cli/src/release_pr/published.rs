use super::{
    forge_error,
    plan::{destinations, latest_heading},
};
use bumpthis_config::Config;
use bumpthis_core::Diagnostic;
use bumpthis_forge::{Branch, Forge, GitHub, ObjectId, ReleasePulls, ReleaseSnapshot, Tag};
use bumpthis_git::TagFormat;
use std::{collections::BTreeSet, path::Path};

/// Stop while a version that a managed release PR wrote has no reachable tag
/// or no public GitHub release.
pub(super) fn require_last_release(
    hub: &GitHub,
    snapshot: &ReleaseSnapshot,
    config: &Config,
    base: &Branch,
) -> Result<(), Diagnostic> {
    let root = snapshot.path();
    let target = snapshot.target.as_str();
    let tags: BTreeSet<_> = bumpthis_git::reachable_tags_at(root, target)?
        .into_iter()
        .collect();
    let mut findings = Vec::new();
    let mut origins = BTreeSet::new();
    let mut rerun = false;
    let mut publish_draft = false;
    for (name, path) in destinations(config)? {
        let Some((version, line)) = latest_heading(root, target, &path, config, &name)? else {
            continue;
        };
        let version = version.as_str();
        let (origin, origin_path) = bumpthis_git::line_source(root, target, &path, line)?;
        let (candidates, configured_draft) =
            match former_settings(root, &origin, &origin_path, &name, version) {
                Some((tag, draft)) => (vec![tag], draft),
                // Today's tag format would only be a guess.
                None => (
                    version_tags(root, target, &origin, config, &name, version)?,
                    config
                        .components
                        .get(&name)
                        .map_or(config.draft, |c| c.draft),
                ),
            };
        let mut tag = None;
        let mut released = false;
        for candidate in candidates {
            let candidate = Tag::new(&candidate).map_err(forge_error)?;
            released = hub
                .release_by_tag(&candidate)
                .map_err(forge_error)?
                .is_some();
            tag = Some(candidate);
            if released {
                break;
            }
        }
        let tagged = tag.as_ref().is_some_and(|tag| tags.contains(tag.as_str()));
        if tagged && released {
            continue;
        }

        // Another tool can leave the same kind of heading in an adopted repository.
        let commit = ObjectId::new(&origin).map_err(forge_error)?;
        let pull = hub.managed_release_pull(&commit, base);
        let pull = if snapshot.is_managed_commit(&commit).map_err(forge_error)? {
            // The pull request only adds detail to the message here.
            pull.ok().flatten()
        } else {
            let Some(pull) = pull.map_err(forge_error)? else {
                continue;
            };
            Some(pull)
        };

        let record = match &tag {
            Some(tag) if !released => hub
                .drafts()
                .and_then(|drafts| drafts.lookup(tag))
                .map_err(forge_error)?,
            _ => None,
        };
        // The lookup by tag can lag behind the list for a new release.
        let released = released || record.as_ref().is_some_and(|record| !record.draft);
        if tagged && released {
            continue;
        }

        let mut missing = Vec::new();
        if tag.is_none() {
            missing.push(format!(
                "there is no tag for this version in the history of {}",
                base.as_str()
            ));
        } else if !tagged {
            missing.push(format!(
                "the tag is not in the history of {}",
                base.as_str()
            ));
        }
        if tag.is_some() && !released {
            missing.push(if record.is_some() {
                "the GitHub release is still a draft".into()
            } else {
                "there is no GitHub release".into()
            });
        }
        publish_draft |= configured_draft && !released;
        rerun |= !tagged || !released && (record.is_none() || !configured_draft);
        let label = if name == "." {
            version.to_owned()
        } else {
            format!("{name} {version}")
        };
        let source = match &pull {
            Some(pull) => format!(
                "release pull request #{}, merge commit {}",
                pull.number,
                pull.merge_commit_sha.as_deref().unwrap_or(&origin)
            ),
            None => format!("release commit {origin}"),
        };
        let tag = tag.map_or_else(String::new, |tag| format!(" with tag {}", tag.as_str()));
        findings.push(format!(
            "{label}{tag} from {source}: {}.",
            missing.join(" and ")
        ));
        origins.insert(origin);
    }
    if findings.is_empty() {
        return Ok(());
    }
    let merge = if origins.len() == 1 {
        "that merge"
    } else {
        "each named merge"
    };
    let repair = match (rerun, publish_draft) {
        (false, _) => "Publish the draft release".to_owned(),
        (true, false) => format!("Rerun the release run of {merge} to finish publication"),
        (true, true) => format!(
            "Rerun the release run of {merge} to finish publication and publish its draft release"
        ),
    };
    Err(Diagnostic::new(
        "release.unpublished",
        format!(
            "The previous release is not published. {}",
            findings.join(" ")
        ),
        format!("{repair}, then rerun this run."),
    ))
}

/// The tag and draft setting from the configuration that governed the release PR.
/// None if that configuration or the component behind this changelog is unknown.
fn former_settings(
    root: &Path,
    origin: &str,
    origin_path: &str,
    name: &str,
    version: &str,
) -> Option<(String, bool)> {
    let past = bumpthis_config::load_at_revision(root, &format!("{origin}^1")).ok()?;
    // The component can have a new name and a new path since the release.
    let names: Vec<_> = destinations(&past)
        .ok()?
        .into_iter()
        .filter(|(_, path)| path == origin_path)
        .map(|(name, _)| name)
        .collect();
    let name = match names.as_slice() {
        [only] => only,
        shared => shared.iter().find(|former| *former == name)?,
    };
    let tag = tag_format(&past, name).ok()?.tag(version);
    let draft = past.components.get(name).map_or(past.draft, |c| c.draft);
    Some((tag, draft))
}

fn tag_format(config: &Config, name: &str) -> Result<TagFormat, Diagnostic> {
    let component = config.components.get(name);
    let template = component.map_or(&config.tag_template, |c| &c.tag_template);
    TagFormat::for_component(component.map(|_| name), Some(template))
}

/// Tags since the release commit that carry this version and belong to no other component.
fn version_tags(
    root: &Path,
    target: &str,
    origin: &str,
    config: &Config,
    name: &str,
    version: &str,
) -> Result<Vec<String>, Diagnostic> {
    let mut tags = bumpthis_git::tags_in_range(root, target, Some(origin))?;
    tags.retain(|tag| has_version(tag, version));
    for other in config.components.keys().filter(|other| *other != name) {
        let taken = tag_format(config, other)?.tag(version);
        tags.retain(|tag| *tag != taken);
    }
    Ok(tags)
}

/// Whether the text contains the version and not only a part of a longer number.
fn has_version(text: &str, version: &str) -> bool {
    let number = |c: char| c.is_ascii_digit() || c == '.';
    text.match_indices(version).any(|(at, _)| {
        !text[..at].ends_with(number) && !text[at + version.len()..].starts_with(number)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_carries_only_its_complete_version() {
        for tag in ["v0.1.0", "0.1.0", "lib@0.1.0", "0.1.0-release"] {
            assert!(has_version(tag, "0.1.0"), "{tag}");
        }
        for tag in ["v10.1.0", "v0.1.01", "v0.1.0.2", "v2.0.1.0", "v0.1"] {
            assert!(!has_version(tag, "0.1.0"), "{tag}");
        }
    }
}
