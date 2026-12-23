//! Comment on an item only once all its component memberships are known.
use super::{VerifiedRelease, closing, invalid};
use crate::dry_run::{Plan, State};
use crate::{release_pr::forge_error, repository::component_history};
use bumpthis_core::Diagnostic;
use bumpthis_forge::{ObjectId, ReleasePulls, ReleasedItem, ReleasedPull};
use bumpthis_git::{TagFormat, read_release_state_for_scheme};
use std::collections::{BTreeMap, BTreeSet};

/// Follow-up settings from the revision that governed the release.
pub(super) struct Settings {
    pub comment: bool,
    /// Unset closes issues where that is possible and stays silent elsewhere.
    pub close: Option<bool>,
    pub integration_branches: Vec<String>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Tasks {
    comment: bool,
    close: bool,
    /// Why an explicit request to close issues has no effect.
    pub closing_unavailable: Option<&'static str>,
}

impl Settings {
    pub fn tasks(&self, client: &dyn ReleasePulls) -> Tasks {
        let unavailable = if self.integration_branches.is_empty() {
            Some("no pull request qualifies without integration-branches")
        } else if !client.closes_issues() {
            Some("close-released-issues requires GitHub or GitLab")
        } else {
            None
        };
        Tasks {
            comment: self.comment,
            close: self.close != Some(false) && unavailable.is_none(),
            closing_unavailable: unavailable.filter(|_| self.close == Some(true)),
        }
    }
}

impl Tasks {
    pub fn any(&self) -> bool {
        self.comment || self.close
    }
}

pub(super) enum Mode<'a> {
    Publish(&'a [Option<String>]),
    Preview(&'a mut Plan),
}

impl Mode<'_> {
    pub fn deferred(&mut self, message: String) {
        match self {
            Self::Preview(plan) => plan.add(State::NotVerifiable, message),
            Self::Publish(_) => eprintln!("{message}"),
        }
    }

    /// Show in a preview that nothing is left to do.
    pub fn done(&mut self, message: String) {
        if let Self::Preview(plan) = self {
            plan.add(State::Done, message);
        }
    }
}

pub(super) fn usable_link(url: Option<&str>) -> Option<&str> {
    url.filter(|url| url.starts_with("https://") && !url.contains(char::is_whitespace))
}

fn name(item: ReleasedItem) -> String {
    match item {
        ReleasedItem::Pull(n) => format!("pull request #{n}"),
        ReleasedItem::Issue(n) => format!("issue #{n}"),
    }
}

pub(super) fn run(
    release: &VerifiedRelease,
    client: &dyn ReleasePulls,
    tasks: Tasks,
    mut mode: Mode,
) -> Result<(), Diagnostic> {
    let forge = client.release_comments().map_err(forge_error)?;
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
        let (report, _) = crate::prediction::score_range(
            &state,
            &config,
            component,
            state.current_stable_version(),
            &change_files,
        )?;
        for change in report.release_commits() {
            commits
                .entry(change.id.clone())
                .or_default()
                .insert(entry.clone());
        }
    }
    let mut pulls = BTreeMap::<u64, (ReleasedPull, BTreeSet<String>)>::new();
    // An unresolved commit can belong to any pull request and add its entries there.
    let mut unresolved = BTreeSet::new();
    for (id, entries) in commits {
        let id = ObjectId::new(&id).map_err(forge_error)?;
        let pull = match forge.pull(&id, &config.integration_branches) {
            Ok(pull) => pull,
            Err(error) => {
                mode.deferred(format!(
                    "Release comments: cannot resolve pull request for commit {}: {error}",
                    id.as_str()
                ));
                unresolved.extend(entries);
                continue;
            }
        };
        if let Some(pull) = pull
            && Some(pull.number) != release.number
            && Some(pull.number) != release.repo.promotion
        {
            pulls
                .entry(pull.number)
                .or_insert_with(|| (pull, BTreeSet::new()))
                .1
                .extend(entries);
        }
    }
    let closures = if tasks.close {
        let qualifying: Vec<_> = pulls
            .values()
            .filter(|(pull, _)| {
                let base = pull.base.as_ref();
                base.is_some_and(|base| config.integration_branches.contains(base))
            })
            .collect();
        let unread = unresolved.clone();
        closing::plan(client, &forge, &qualifying, unread, &mut mode).unwrap_or_else(|error| {
            for (pull, _) in &qualifying {
                mode.deferred(format!(
                    "Released issues of pull request #{} stay open: {}",
                    pull.number, error.message
                ));
            }
            BTreeMap::new()
        })
    } else {
        BTreeMap::new()
    };
    let mut items = BTreeMap::<ReleasedItem, BTreeSet<String>>::new();
    for (pull, (_, entries)) in pulls.into_iter().filter(|_| tasks.comment) {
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
    let closing: BTreeSet<_> = closures.keys().copied().collect();
    for (issue, entries) in closures {
        items
            .entry(ReleasedItem::Issue(issue))
            .or_default()
            .extend(entries);
    }
    items.retain(|item, entries| {
        let complete = unresolved.is_subset(entries);
        if !complete {
            mode.deferred(format!(
                "Release comment on {} deferred: its list of released components may be incomplete.",
                name(*item)
            ));
        }
        complete
    });
    if items.is_empty() {
        return Ok(());
    }
    let runner = forge.runner();
    let marker = format!("<!-- bumpthis:release:{} -->", release.repo.commit.as_str());
    for (item, entries) in items {
        let closes = match item {
            ReleasedItem::Issue(issue) if closing.contains(&issue) => Some(issue),
            _ => None,
        };
        let runner = match &runner {
            Ok(runner) => runner,
            Err(error) => {
                let open = closes.map_or("", |_| " and the issue stays open");
                mode.deferred(format!(
                    "Release comment on {} deferred{open}: cannot confirm the publishing account: {error}",
                    name(item)
                ));
                continue;
            }
        };
        let message = format!(
            "Released in:\n\n{}",
            entries
                .into_iter()
                .map(|e| format!("- {e}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        if let Mode::Preview(plan) = &mut mode {
            let action = format!("Release comment on {}: {message}", name(item));
            match forge.delivered(item, runner, &marker) {
                Ok(done) => plan.add(State::from_done(done), action),
                Err(err) => plan.add(State::NotVerifiable, format!("{action} ({err})")),
            }
            if let Some(issue) = closes {
                plan.add(State::Planned, format!("Close issue #{issue}"));
            }
            continue;
        }
        let delivery = forge.deliver(item, runner, &marker, &message);
        if let Err(error) = &delivery {
            eprintln!("Release comment for {item:?}: delivery unconfirmed ({error}).");
        }
        if let Some(issue) = closes {
            if delivery.is_err() {
                eprintln!("Issue #{issue} stays open until its release comment is confirmed.");
            } else if let Err(error) = forge.close_issue(issue) {
                eprintln!("Issue #{issue}: closure unconfirmed ({error}).");
            }
        }
    }
    Ok(())
}
