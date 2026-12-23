use super::{
    forge_error,
    plan::{destinations, latest_heading},
};
use bumpthis_config::Config;
use bumpthis_core::Diagnostic;
use bumpthis_forge::{Branch, Forge, GitHub, ObjectId, ReleasePulls, ReleaseSnapshot, Tag};
use bumpthis_git::TagFormat;
use std::collections::BTreeSet;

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
        let origin = bumpthis_git::line_origin(root, target, &path, line)?;
        let (tag, configured_draft) =
            release_settings(snapshot, config, &origin, &name, &path, version.as_str())?;
        let tagged = tags.contains(tag.as_str());
        let released = hub.release_by_tag(&tag).map_err(forge_error)?.is_some();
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

        let record = if released {
            None
        } else {
            hub.drafts()
                .and_then(|drafts| drafts.lookup(&tag))
                .map_err(forge_error)?
        };
        // The lookup by tag can lag behind the list for a new release.
        let released = released || record.as_ref().is_some_and(|record| !record.draft);
        if tagged && released {
            continue;
        }

        let mut missing = Vec::new();
        if !tagged {
            missing.push(format!(
                "the tag is not in the history of {}",
                base.as_str()
            ));
        }
        if !released {
            missing.push(if record.is_some() {
                "the GitHub release is still a draft".into()
            } else {
                "there is no GitHub release".into()
            });
        }
        publish_draft |= configured_draft && !released;
        rerun |= !tagged || !released && (record.is_none() || !configured_draft);
        let label = if name == "." {
            version.to_string()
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
        findings.push(format!(
            "{label} with tag {} from {source}: {}.",
            tag.as_str(),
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
fn release_settings(
    snapshot: &ReleaseSnapshot,
    current: &Config,
    origin: &str,
    name: &str,
    path: &str,
    version: &str,
) -> Result<(Tag, bool), Diagnostic> {
    // The commit can predate bumpthis, so its parent or configuration may not load.
    let past = bumpthis_config::load_at_revision(snapshot.path(), &format!("{origin}^1")).ok();
    let (config, name) = past
        .as_ref()
        .and_then(|past| Some((past, past_name(past, name, path)?)))
        .unwrap_or_else(|| (current, name.to_owned()));
    let component = config.components.get(&name);
    let template = component.map_or(&config.tag_template, |c| &c.tag_template);
    let format = TagFormat::for_component(component.map(|_| name.as_str()), Some(template))?;
    let tag = Tag::new(&format.tag(version)).map_err(forge_error)?;
    Ok((tag, component.map_or(config.draft, |c| c.draft)))
}

/// A renamed component keeps its changelog, which identifies its earlier name.
fn past_name(past: &Config, name: &str, path: &str) -> Option<String> {
    let files = destinations(past).ok()?;
    if files.contains_key(name) {
        return Some(name.to_owned());
    }
    let mut names = files
        .into_iter()
        .filter(|(_, file)| file == path)
        .map(|(name, _)| name);
    names.next().filter(|_| names.next().is_none())
}
