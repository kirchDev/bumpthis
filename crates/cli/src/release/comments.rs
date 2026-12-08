//! Resolve all component memberships before adding the first comment.
use super::{VerifiedRelease, invalid};
use crate::{release_pr::forge_error, repository::component_history};
use bumpthis_core::Diagnostic;
use bumpthis_forge::{ObjectId, ReleasePulls, ReleasedItem};
use bumpthis_git::{StableVersion, TagFormat, read_release_state_in_line};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn run(
    release: &VerifiedRelease,
    client: &dyn ReleasePulls,
    urls: &[Option<String>],
) -> Result<(), Diagnostic> {
    let forge = client.release_comments().map_err(forge_error)?;
    let runner = forge.runner().map_err(forge_error)?;
    let root = release.repo.path();
    release
        .repo
        .select_preparation_base()
        .map_err(forge_error)?;
    let config = bumpthis_config::load_at_revision(root, release.repo.parent.as_str())?;
    let line = config.branch_line(release.base.as_str())?;
    let mut history = (!config.components.is_empty())
        .then(|| component_history(root, &config))
        .transpose()?;
    let mut commits = BTreeMap::<String, BTreeSet<String>>::new();
    for (publication, url) in release.releases.iter().zip(urls) {
        let url = url
            .as_deref()
            .filter(|url| url.starts_with("https://") && !url.contains(char::is_whitespace))
            .ok_or_else(|| {
                invalid(format!(
                    "Missing release link for {}.",
                    publication.tag.as_str()
                ))
            })?;
        let name = &publication.name;
        let version = publication.section.version.as_str();
        let label = if name == "." {
            format!("v{version}")
        } else {
            format!("{name} v{version}")
        };
        let entry = format!("{label} — {url}");
        let component = config.components.get(name);
        let state = match (component, &mut history) {
            (Some(settings), Some(history)) => {
                let format = TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
                history.read_in_line(&format, &settings.path, line)?
            }
            _ => {
                let format = TagFormat::for_component(None, Some(&config.tag_template))?;
                read_release_state_in_line(root, &format, line)?
            }
        };
        let stage = StableVersion::parse(state.current_version())
            .expect("validated version")
            .stage();
        for change in state
            .bump(stage, config.rules_for(component))
            .release_commits()
        {
            commits
                .entry(change.id.clone())
                .or_default()
                .insert(entry.clone());
        }
    }
    let mut pulls = BTreeMap::<u64, BTreeSet<String>>::new();
    for (id, entries) in commits {
        let pull = forge
            .pull(&ObjectId::new(&id).map_err(forge_error)?)
            .map_err(|error| {
                invalid(format!(
                    "Cannot resolve pull request for commit {id}: {error}"
                ))
            })?;
        if let Some(number) = pull
            && number != release.number
            && Some(number) != release.repo.promotion
        {
            pulls.entry(number).or_default().extend(entries);
        }
    }
    let mut issues = BTreeMap::<ReleasedItem, BTreeSet<String>>::new();
    // A missing relationship could leave a shared issue with an incomplete component list.
    let mut complete = true;
    for (&pull, entries) in &pulls {
        match forge.closed_issues(pull) {
            Ok(numbers) => {
                for number in numbers {
                    issues
                        .entry(ReleasedItem::Issue(number))
                        .or_default()
                        .extend(entries.iter().cloned());
                }
            }
            Err(error) => {
                eprintln!(
                    "Release comments: cannot confirm issues closed by pull request #{pull}: {error}"
                );
                complete = false;
            }
        }
    }
    let mut items: BTreeMap<_, _> = pulls
        .into_iter()
        .map(|(n, entries)| (ReleasedItem::Pull(n), entries))
        .collect();
    if complete {
        items.extend(issues);
    }
    if items.is_empty() {
        return Ok(());
    }
    let marker = format!("<!-- bumpthis:release:{} -->", release.repo.commit.as_str());
    forge
        .with_lock(&release.repo.commit, || {
            for (item, entries) in items {
                let message = format!(
                    "Released in:\n\n{}",
                    entries
                        .into_iter()
                        .map(|e| format!("- {e}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                );
                if let Err(error) = forge.deliver(item, &runner, &marker, &message) {
                    eprintln!("Release comment for {item:?}: delivery unconfirmed ({error}).");
                }
            }
        })
        .map_err(forge_error)
}
