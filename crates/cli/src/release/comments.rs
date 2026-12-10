//! Resolve all component memberships before adding the first comment.
use super::{VerifiedRelease, invalid};
use crate::dry_run::{Plan, State};
use crate::{release_pr::forge_error, repository::component_history};
use bumpthis_core::Diagnostic;
use bumpthis_forge::{ObjectId, ReleasePulls, ReleasedItem};
use bumpthis_git::{TagFormat, read_release_state_for_scheme};
use std::collections::{BTreeMap, BTreeSet};

pub(super) enum Mode<'a> {
    Publish(&'a [Option<String>]),
    Preview(&'a mut Plan),
}

impl Mode<'_> {
    fn deferred(&mut self, message: String) {
        match self {
            Self::Preview(plan) => plan.add(State::NotVerifiable, message),
            Self::Publish(_) => eprintln!("{message}"),
        }
    }
}

pub(super) fn usable_link(url: Option<&str>) -> Option<&str> {
    url.filter(|url| url.starts_with("https://") && !url.contains(char::is_whitespace))
}

pub(super) fn run(
    release: &VerifiedRelease,
    client: &dyn ReleasePulls,
    mut mode: Mode,
) -> Result<(), Diagnostic> {
    let forge = client.release_comments().map_err(forge_error)?;
    let runner = forge.runner().map_err(forge_error)?;
    let root = release.repo.path();
    release
        .repo
        .select_integration_parent()
        .map_err(forge_error)?;
    let config = bumpthis_config::load_at_revision(root, release.repo.parent.as_str())?;
    let change_files = bumpthis_config::changesets::read(
        root,
        &bumpthis_git::head_commit(root)?.expect("verified integration parent"),
        &config,
    )?;
    let line = config.branch_line(release.base.as_str())?;
    let mut history = (!config.components.is_empty())
        .then(|| component_history(root, &config))
        .transpose()?;
    let mut commits = BTreeMap::<String, BTreeSet<String>>::new();
    for (index, publication) in release.releases.iter().enumerate() {
        let name = &publication.name;
        let version = publication.section.version.as_str();
        let label = if name == "." {
            format!("v{version}")
        } else {
            format!("{name} v{version}")
        };
        let entry = match &mode {
            Mode::Preview(_) => label,
            Mode::Publish(urls) => {
                let url = usable_link(urls[index].as_deref()).ok_or_else(|| {
                    invalid(format!(
                        "Missing release link for {}.",
                        publication.tag.as_str()
                    ))
                })?;
                format!("{label} — {url}")
            }
        };
        let component = config.components.get(name);
        let state = match (component, &mut history) {
            (Some(settings), Some(history)) => {
                let format = TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
                history.read_with_scheme(
                    &format,
                    Some(&settings.path),
                    line,
                    None,
                    settings.version_scheme,
                )?
            }
            _ => {
                let format = TagFormat::for_component(None, Some(&config.tag_template))?;
                read_release_state_for_scheme(root, &format, line, config.version_scheme)?
            }
        };
        for file in &change_files.files {
            if file.components.contains_key(name) && file.pending(name, &state) {
                for id in [file.origin(&state), file.updated[name].as_str()] {
                    if state.pull_requests.pending(id) {
                        commits
                            .entry(id.to_owned())
                            .or_default()
                            .insert(entry.clone());
                    }
                }
            }
        }
        let current = crate::repository::version_scheme(&config, component)
            .implementation()
            .parse_stable(state.current_version())
            .expect("validated version");
        let (report, _) =
            crate::prediction::score_range(&state, &config, component, &current, &change_files)?;
        for change in report.release_commits() {
            commits
                .entry(change.id.clone())
                .or_default()
                .insert(entry.clone());
        }
    }
    let mut pulls = BTreeMap::<u64, BTreeSet<String>>::new();
    for (id, entries) in commits {
        let pull = match forge.pull(&ObjectId::new(&id).map_err(forge_error)?) {
            Ok(pull) => pull,
            Err(error) => {
                mode.deferred(format!(
                    "Release comments deferred: cannot resolve pull request for commit {id}: {error}"
                ));
                return Ok(());
            }
        };
        if let Some(number) = pull
            && Some(number) != release.number
            && Some(number) != release.repo.promotion
        {
            pulls.entry(number).or_default().extend(entries);
        }
    }
    let mut items = BTreeMap::<ReleasedItem, BTreeSet<String>>::new();
    for (pull, entries) in pulls {
        let closures = forge.visit_closed_issues(pull, |issue, closed| match closed {
            Ok(true) => {
                items.entry(ReleasedItem::Issue(issue)).or_default().extend(entries.iter().cloned());
            }
            Ok(false) => {}
            Err(error) => mode.deferred(format!("Release comments: cannot confirm that pull request #{pull} closed issue #{issue}: {error}")),
        });
        if let Err(error) = closures {
            mode.deferred(format!(
                "Release comments: cannot confirm issues closed by pull request #{pull}: {error}"
            ));
        }
        items.insert(ReleasedItem::Pull(pull), entries);
    }
    let marker = format!("<!-- bumpthis:release:{} -->", release.repo.commit.as_str());
    for (item, entries) in items {
        let message = format!(
            "Released in:\n\n{}",
            entries
                .into_iter()
                .map(|e| format!("- {e}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        if let Mode::Preview(plan) = &mut mode {
            let target = match item {
                ReleasedItem::Pull(n) => format!("pull request #{n}"),
                ReleasedItem::Issue(n) => format!("issue #{n}"),
            };
            let action = format!("Release comment on {target}: {message}");
            match forge.delivered(item, &runner, &marker) {
                Ok(done) => plan.add(State::from_done(done), action),
                Err(err) => plan.add(State::NotVerifiable, format!("{action} ({err})")),
            }
            continue;
        }
        if let Err(error) = forge.deliver(item, &runner, &marker, &message) {
            eprintln!("Release comment for {item:?}: delivery unconfirmed ({error}).");
        }
    }
    Ok(())
}
