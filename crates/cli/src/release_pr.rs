pub(crate) mod changelog;
mod commands;
pub(crate) mod plan;
mod published;
mod summaries;

use bumpthis_core::Diagnostic;
use bumpthis_forge::{
    AppIdentity, BitbucketCloud, BitbucketToken, Branch, Capability, Change, Error, GitHub, GitLab,
    GitLabToken, Gitea, GiteaToken, ObjectId, PullRequest, ReleasePulls, ReleaseSnapshot,
    Repository, Token,
};
use std::{path::PathBuf, thread, time::Duration};

#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum Provider {
    Github,
    Gitlab,
    #[value(alias = "forgejo")]
    Gitea,
    Bitbucket,
}

#[derive(clap::Args)]
pub struct Args {
    /// Commit to the target branch and publish the stable release in this run.
    #[arg(long, conflicts_with_all = ["promote", "prerelease", "github_release_only"])]
    direct: bool,
    /// Allow changes to the managed branch and its pull request.
    #[arg(long)]
    pub(crate) write: bool,
    /// Show the ordered plan without making changes.
    #[arg(long, conflicts_with = "write")]
    pub(crate) dry_run: bool,
    #[command(flatten)]
    connection: Connection,
    #[command(flatten)]
    plan: PlanArgs,
    /// Prepare a stable release from this published candidate PR.
    #[arg(long, value_name = "CANDIDATE_PR", conflicts_with_all = ["prerelease","accept_summary","clear_summaries","github_release_only"])]
    promote: Option<u64>,
}

#[derive(clap::Args)]
pub(crate) struct PlanArgs {
    /// Freeze a reviewed changelog --summarize output in this PR. Repeat for named components.
    #[arg(long, value_name = "[COMPONENT=]FILE")]
    accept_summary: Vec<String>,
    /// Remove accepted summaries when refreshing the managed pull request.
    #[arg(long, conflicts_with = "accept_summary")]
    clear_summaries: bool,
    /// Prepare a numbered release candidate (for example rc or beta).
    #[arg(long, value_name = "CHANNEL")]
    prerelease: Option<bumpthis_core::CandidateChannel>,
    /// UTC release date (YYYY-MM-DD, defaults to today).
    #[arg(long)]
    date: Option<String>,
    /// Cargo.toml owning a shared workspace.package.version.
    #[arg(long)]
    workspace_owner: Vec<String>,
}

#[derive(clap::Args)]
pub(crate) struct Connection {
    /// Repository in namespace/project form (otherwise discover the remote).
    #[arg(long, conflicts_with = "remote")]
    project: Option<String>,
    /// Local repository for remote discovery.
    #[arg(long, default_value = ".")]
    path: PathBuf,
    /// Name of the Git remote to discover.
    #[arg(long)]
    remote: Option<String>,
    /// Target branch of the release pull request.
    #[arg(long)]
    pub(crate) target: String,
    /// Forge provider (Forgejo uses gitea).
    #[arg(long, value_enum, default_value = "github")]
    forge: Provider,
    /// Trusted token host, chosen independently of repository discovery.
    #[arg(long)]
    host: Option<String>,
    /// Require GitHub to sign the managed commit as the github.com Actions bot.
    #[arg(long, conflicts_with = "github_app_signing")]
    github_actions_signing: bool,
    /// Require GitHub to sign the managed commit as the bot of this GitHub App.
    #[arg(long, value_name = "USER_ID+APP_SLUG")]
    github_app_signing: Option<AppIdentity>,
    /// Reject package publishing and verified artifacts in the GitHub release configuration.
    /// With release-pr, also stop while the previous release is unpublished.
    #[arg(long)]
    pub(crate) github_release_only: bool,
    /// Complete HTTPS API base for a self-hosted instance.
    #[arg(long)]
    api_base: Option<String>,
}

pub(crate) fn forge_error(error: Error) -> Diagnostic {
    Diagnostic::new(
        "release.forge",
        error.to_string(),
        "Check the selected repository, token and forge permissions.",
    )
}

impl Connection {
    pub(crate) fn client(&self) -> Result<Box<dyn ReleasePulls>, Error> {
        if self.github_release_only && !matches!(self.forge, Provider::Github) {
            return Err(Error::Invalid("--github-release-only requires GitHub"));
        }
        let host = self.host.as_deref().unwrap_or(match self.forge {
            Provider::Github => "github.com",
            Provider::Gitlab => "gitlab.com",
            Provider::Gitea => "codeberg.org",
            Provider::Bitbucket => "bitbucket.org",
        });
        let repo = match &self.project {
            Some(project) => Repository::new(host, project)?,
            None => Repository::from_git(&self.path, self.remote.as_deref())?,
        };
        let base = self.api_base.as_deref();
        let signer = if self.github_actions_signing {
            Some(AppIdentity::actions())
        } else {
            self.github_app_signing.clone()
        };
        if signer.is_some() && (!matches!(self.forge, Provider::Github) || host != "github.com") {
            return Err(Error::Invalid("GitHub App signing requires github.com"));
        }
        Ok(match self.forge {
            Provider::Github => {
                Box::new(GitHub::new(repo, base, Token::from_env(host)?)?.with_app_signing(signer))
            }
            Provider::Gitlab => Box::new(GitLab::new(repo, base, GitLabToken::from_env(host)?)?),
            Provider::Gitea => Box::new(Gitea::new(repo, base, GiteaToken::from_env(host)?)?),
            Provider::Bitbucket if base.is_none() && host == "bitbucket.org" => {
                Box::new(BitbucketCloud::new(repo, BitbucketToken::from_env()?)?)
            }
            Provider::Bitbucket => {
                return Err(Error::Invalid(
                    "Bitbucket Cloud requires its default host and API base",
                ));
            }
        })
    }
}

// Convert days since the Unix epoch to a proleptic Gregorian date in UTC.
fn today() -> Result<String, Diagnostic> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| {
        Diagnostic::new(
            "release.invalid_date",
            "System clock predates the Unix epoch.",
            "Supply an explicit --date.",
        )
    })?;
    let days = elapsed.as_secs() / 86400 + 719468;
    let era = days / 146097;
    let day = days % 146097;
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let doy = day - (365 * year + year / 4 - year / 100);
    let month = (5 * doy + 2) / 153;
    let d = doy - (153 * month + 2) / 5 + 1;
    let m = if month < 10 { month + 3 } else { month - 9 };
    let y = year + era * 400 + u64::from(m <= 2);
    Ok(format!("{y:04}-{m:02}-{d:02}"))
}

// Well below the 65,536 characters GitHub accepts, to leave room for stricter forges.
const BODY_LIMIT: usize = 30_000;

fn pull_body(marker: &str, notes: &[String]) -> String {
    let mut body = String::new();
    let mut length = 0;
    for line in notes.join("\n").lines() {
        length += line.chars().count() + 1;
        if length > BODY_LIMIT {
            body.push_str(
                "\nThe changelog files in this pull request contain the remaining entries.\n",
            );
            break;
        }
        body.push_str(line);
        body.push('\n');
    }
    // The blank line keeps the rule from turning the last entry into a heading.
    format!("{}\n\n---\n\n{marker}", body.trim_end())
}

enum PullObservation {
    Current(Option<PullRequest>),
    RefsChanged,
}

fn read_current_pull(
    expected: Option<&ObjectId>,
    read_pull: impl Fn() -> Result<Option<PullRequest>, Error>,
    refs_current: impl Fn() -> Result<bool, Error>,
) -> Result<PullObservation, Diagnostic> {
    let mut backoff_ms = [100, 200, 400, 800, 1600, 2000].into_iter();
    loop {
        let pull = read_pull().map_err(forge_error)?;
        if !refs_current().map_err(forge_error)? {
            return Ok(PullObservation::RefsChanged);
        }
        if pull
            .as_ref()
            .is_none_or(|pr| Some(&pr.head_oid) == expected)
        {
            return Ok(PullObservation::Current(pull));
        }
        let Some(delay) = backoff_ms.next() else {
            return Err(Diagnostic::new(
                "release.forge_head_lag",
                "The forge still reports a pull request head that differs from the managed Git ref.",
                "Retry after the forge refreshes the pull request.",
            ));
        };
        thread::sleep(Duration::from_millis(delay));
    }
}

fn require_no_pull(
    client: &dyn ReleasePulls,
    base: &Branch,
    head: &Branch,
) -> Result<(), Diagnostic> {
    if let Some(pr) = client.open_pull(head, base).map_err(forge_error)? {
        return Err(Diagnostic::new(
            "release.open_pull",
            format!("Release pull request #{} is open.", pr.number),
            "Close or merge it before running a direct release.",
        ));
    }
    Ok(())
}

pub fn run(args: Args, json: bool) -> Result<(), Diagnostic> {
    if !args.write {
        return Err(Diagnostic::new(
            "release.opt_in",
            "Release PR writes require explicit opt-in.",
            "Pass --write to manage the release pull request.",
        ));
    }
    reconcile(
        args.connection,
        args.plan,
        json,
        args.promote,
        None,
        None,
        args.direct,
    )
}

pub(crate) fn preview(args: Args, plan: &mut crate::dry_run::Plan) -> Result<(), Diagnostic> {
    reconcile(
        args.connection,
        args.plan,
        false,
        args.promote,
        None,
        Some(plan),
        args.direct,
    )
}

type ConfirmPull =
    fn(&ReleaseSnapshot, Option<&PullRequest>, &plan::Plan) -> Result<bool, Diagnostic>;

pub(crate) fn reconcile(
    connection: Connection,
    args: PlanArgs,
    json: bool,
    promote: Option<u64>,
    confirm: Option<ConfirmPull>,
    mut preview: Option<&mut crate::dry_run::Plan>,
    direct: bool,
) -> Result<(), Diagnostic> {
    let base = Branch::new(&connection.target).map_err(forge_error)?;
    if ["bumpthis/release/", "bumpthis/pending/"]
        .iter()
        .any(|prefix| base.as_str().starts_with(prefix))
    {
        return Err(forge_error(Error::Invalid(
            "Choose a target outside the managed branch namespace",
        )));
    }
    let head = Branch::new(&format!("bumpthis/release/{}", base.as_str())).map_err(forge_error)?;
    let client = connection.client().map_err(forge_error)?;
    let cloud = client.bitbucket_cloud().is_some();
    let required = if direct && cloud {
        &[
            Capability::ManagedBranch,
            Capability::PullRequestMetadata,
            Capability::TagCreate,
        ][..]
    } else if direct && client.package_registry().is_some() {
        &[
            Capability::ManagedBranch,
            Capability::PullRequestMetadata,
            Capability::ReleaseLookup,
        ][..]
    } else if direct {
        &[
            Capability::ManagedBranch,
            Capability::PullRequestMetadata,
            Capability::ReleaseLookup,
            Capability::ReleaseCreate,
        ][..]
    } else {
        &[
            Capability::ManagedBranch,
            Capability::ManagedPullRequest,
            Capability::PullRequestMetadata,
        ][..]
    };
    crate::dry_run::Plan::capabilities(client.as_ref(), required, preview.as_deref_mut())?;
    let remote = client.git_remote().map_err(forge_error)?;
    let date = match &args.date {
        Some(date) => date.clone(),
        None => today()?,
    };
    let title = format!("chore: release {}", base.as_str());
    for _ in 0..4 {
        let snapshot = if direct {
            remote.capture_direct(&base, &head)
        } else {
            remote.capture(&base, &head)
        }
        .map_err(forge_error)?;
        let Some(snapshot) = snapshot else {
            if direct {
                return Err(forge_error(Error::Invalid(
                    "Release refs moved. Rerun to calculate a new plan.",
                )));
            }
            continue;
        };
        if let Some(plan) = preview.as_deref_mut() {
            plan.revision = Some(snapshot.target.as_str().into());
        }
        let observe = |expected: Option<&ObjectId>| {
            read_current_pull(
                expected,
                || client.open_pull(&head, &base),
                || snapshot.current(&remote, expected),
            )
        };
        let pull = if direct {
            require_no_pull(client.as_ref(), &base, &head)?;
            use bumpthis_forge::PendingDirect;
            match remote.pending_state(&snapshot).map_err(forge_error)? {
                Some(PendingDirect::Landed(repo)) => {
                    return crate::release::direct::resume(
                        client.as_ref(),
                        &base,
                        repo,
                        json,
                        preview,
                    );
                }
                Some(PendingDirect::Unlanded(repo)) => {
                    let release = crate::release::direct::load(client.as_ref(), &base, repo)?;
                    release.check_unlanded(client.as_ref())?;
                    if release.repo.parent == snapshot.target {
                        if let Some(plan) = preview {
                            plan.add(
                                crate::dry_run::State::Planned,
                                "Push pending release commit to the target branch",
                            );
                            return release.preview_new_commit(client.as_ref(), plan);
                        }
                        release.check_direct_publication(client.as_ref())?;
                        remote
                            .land_direct(&snapshot, &release.repo)
                            .map_err(forge_error)?;
                        return release.publish_direct(client.as_ref(), json);
                    }
                    if let Some(plan) = preview.as_deref_mut() {
                        plan.add(
                            crate::dry_run::State::Planned,
                            "Remove stale pending branch and recalculate the release",
                        );
                    } else {
                        remote
                            .remove_pending(&base, snapshot.path(), &release.repo.commit)
                            .map_err(forge_error)?;
                        continue;
                    }
                }
                None => {}
            }
            None
        } else {
            let PullObservation::Current(pull) = observe(snapshot.previous.as_ref())? else {
                continue;
            };
            pull
        };
        if let Some(pr) = &pull
            && (pr.title != title || !bumpthis_forge::is_managed_body(&pr.body, &base))
        {
            return Err(forge_error(Error::Invalid(
                "Unrecognised manual edit to the managed pull request. Restore its title and the \"Managed by\" line in its body before retrying.",
            )));
        }
        let summaries = summaries::Summaries::load(&args.accept_summary, args.clear_summaries)?;
        let load = if connection.github_release_only {
            bumpthis_config::load_github_release_at_revision
        } else {
            bumpthis_config::load_at_revision
        };
        let config = load(snapshot.path(), snapshot.target.as_str())?;
        // Only release-pr runs this check, not the interactive review that passes `confirm`.
        if connection.github_release_only
            && confirm.is_none()
            && let Some(hub) = client.github()
        {
            published::require_last_release(hub, &snapshot, &config, &base)?;
        }
        if pull.is_some()
            && promote.is_none()
            && let Some(gitlab) = client.package_registry()
        {
            gitlab
                .require_merge_request_notes(false)
                .map_err(forge_error)?;
        }
        let mut commands = match (&pull, promote) {
            (Some(pr), None) => commands::Commands::read(
                &client.discussion(pr.number).map_err(forge_error)?,
                &config,
                |version| plan::validate_release_as(&snapshot, &config, base.as_str(), version),
            )?,
            _ => commands::Commands::default(),
        };
        commands.instructions.direct = direct;
        let before_commit = config.release_commands.before_commit.clone();
        let exclusions = config.dependency_update_exclusions.clone();
        if let Some(command) = &before_commit {
            crate::release_commands::check_paths(command, plan::destinations(&config)?.values())?;
        }
        let ((mut edits, notes), versions, signoff) = if let Some(number) = promote {
            let promotion = crate::release::promotion::plan(
                client.as_ref(),
                &base,
                number,
                &snapshot.target,
                &date,
                Some(&args.workspace_owner),
                preview.as_deref_mut(),
            )?;
            commands.instructions.api_checks = promotion.api_checks;
            (
                (promotion.edits, promotion.pull_notes),
                promotion.versions,
                promotion.signoff,
            )
        } else {
            let Some(mut plan) = plan::Plan::load(
                &snapshot,
                config,
                base.as_str(),
                args.date.as_deref(),
                args.prerelease.as_ref(),
                &commands,
                preview.as_deref_mut(),
            )?
            else {
                return Ok(());
            };
            if let Some(hub) = client.github() {
                crate::notes::enrich_managed(hub, plan.predictions.values_mut());
            }
            let links = crate::changelog::LinkBase::new(&remote.repository, connection.forge);
            for prediction in plan.predictions.values_mut() {
                prediction.note_links = Some(links.clone());
            }
            if let Some(confirm) = confirm {
                if !confirm(&snapshot, pull.as_ref(), &plan)? {
                    return Ok(());
                }
                // The PR, target, managed head or version tags may change while the prompt is open.
                match observe(snapshot.previous.as_ref())? {
                    PullObservation::Current(current) if current == pull => (),
                    _ => continue,
                }
            }
            let versions = plan
                .predictions
                .iter()
                .filter_map(|(name, p)| Some((name.clone(), p.version_text()?.to_string())))
                .collect();
            for (name, prediction) in &plan.predictions {
                if let (Some(api), Some(version)) =
                    (&prediction.api_evidence, prediction.version_text())
                {
                    commands
                        .instructions
                        .api_checks
                        .insert(name.clone(), format!("Prepared {name} {version}. {api}"));
                }
            }
            let signoff = plan.config.signoff.clone();
            (
                plan::edits(
                    &snapshot,
                    plan,
                    &date,
                    &args.workspace_owner,
                    &summaries,
                    preview.as_deref_mut(),
                )?,
                versions,
                signoff,
            )
        };
        commands
            .replies
            .retain(|reply| !edits.is_empty() || (pull.is_some() && reply.starts_with("Ignored")));
        if !commands.replies.is_empty()
            && let Some(gitlab) = client.package_registry()
            && let Err(error) = gitlab.require_merge_request_notes(true)
        {
            if let Some(plan) = preview.as_deref_mut() {
                plan.add(crate::dry_run::State::Blocked, error.to_string());
            } else {
                return Err(forge_error(error));
            }
        }
        if !edits.is_empty()
            && let Some(command) = &before_commit
        {
            crate::release_commands::before_commit(
                &snapshot,
                &mut edits,
                command,
                &versions,
                preview.is_some(),
            )?;
            exclusions.check_edits(edits.keys())?;
        }
        if direct {
            if edits.is_empty() {
                if let Some(plan) = preview {
                    plan.add(crate::dry_run::State::Done, "No release pending");
                } else if json {
                    crate::output::success(
                        "release",
                        serde_json::json!({"number":null,"commit":snapshot.target.as_str(),"tags":[],"releases":[]}),
                    );
                } else {
                    println!("No release pending.");
                }
                return Ok(());
            }
            let commit = if let Some(plan) = preview.as_deref_mut() {
                for (path, content) in &edits {
                    plan.file_change(crate::dry_run::State::Planned, path, content.as_deref());
                }
                if let Some(command) = &before_commit {
                    crate::release_commands::preview(
                        plan,
                        crate::dry_run::State::Planned,
                        "Before release commit",
                        command,
                    );
                }
                snapshot.prepare_local(&edits, None, signoff.as_deref(), &commands.instructions)
            } else {
                remote.prepare_with_instructions(
                    &snapshot,
                    &edits,
                    None,
                    signoff.as_deref(),
                    &commands.instructions,
                )
            }
            .map_err(forge_error)?;
            let repo = snapshot.direct_plan(commit).map_err(forge_error)?;
            let release = crate::release::direct::load(client.as_ref(), &base, repo)?;
            if let Some(plan) = preview {
                if before_commit.is_some()
                    || connection.github_app_signing.is_some()
                    || connection.github_actions_signing
                {
                    plan.add(
                        crate::dry_run::State::NotVerifiable,
                        "Final release commit ID",
                    );
                }
                plan.add(
                    crate::dry_run::State::Planned,
                    if cloud {
                        format!(
                            "Create bumpthis/pending/{0}, then push release commit to {0}",
                            base.as_str()
                        )
                    } else {
                        format!(
                            "Push release commit to {0} and create bumpthis/pending/{0} atomically",
                            base.as_str()
                        )
                    },
                );
                return release.preview_new_commit(client.as_ref(), plan);
            }
            release.check_direct_publication(client.as_ref())?;
            require_no_pull(client.as_ref(), &base, &head)?;
            remote
                .land_direct(&snapshot, &release.repo)
                .map_err(forge_error)?;
            return release.publish_direct(client.as_ref(), json);
        }
        if let Some(plan) = preview {
            use crate::dry_run::State;
            if edits.is_empty() {
                if let Some(pr) = &pull {
                    plan.add(
                        State::Planned,
                        format!("Close release pull request #{}", pr.number),
                    );
                } else {
                    plan.add(State::Done, "No release pending");
                }
            } else {
                let current = snapshot
                    .matches_plan(&edits, promote, signoff.as_deref(), &commands.instructions)
                    .map_err(forge_error)?;
                let paths: Vec<_> = edits.keys().map(String::as_str).collect();
                let files = if let Some(previous) = &snapshot.previous {
                    bumpthis_git::read_root_files(snapshot.path(), previous.as_str(), &paths)?
                } else {
                    Default::default()
                };
                for (path, content) in &edits {
                    let matches = match content {
                        Some(content) => {
                            matches!(files.get(path), Some(bumpthis_git::RootFile::Regular(bytes)) if *bytes == content.as_bytes())
                        }
                        None => snapshot.previous.is_some() && !files.contains_key(path),
                    };
                    plan.file_change(State::from_done(matches), path, content.as_deref());
                }
                if let Some(command) = &before_commit {
                    crate::release_commands::preview(
                        plan,
                        State::Planned,
                        "Before release commit",
                        command,
                    );
                }
                plan.add(
                    if before_commit.is_some() {
                        State::NotVerifiable
                    } else {
                        State::from_done(current)
                    },
                    format!("Update managed branch {}", head.as_str()),
                );
                let body = pull_body(bumpthis_forge::MANAGED_MARKER, &notes);
                let matches = pull.as_ref().is_some_and(|pr| pr.body == body);
                plan.add(
                    State::from_done(matches),
                    format!(
                        "{} pull request: {title}\n{body}",
                        if pull.is_some() { "Refresh" } else { "Create" }
                    ),
                );
            }
            for reply in &commands.replies {
                plan.add(State::Planned, format!("Reply: {reply}"));
            }
            if !edits.is_empty() || pull.is_some() {
                plan.add(State::NotVerifiable, "Forge write permissions");
            }
            return Ok(());
        }
        let (state, number, expected) = if edits.is_empty() {
            if !snapshot
                .current(&remote, snapshot.previous.as_ref())
                .map_err(forge_error)?
            {
                continue;
            }
            if let Some(pr) = pull {
                if let Err(error) = client.close_pull(pr.number) {
                    // A competing closer may have already finished, or a new
                    // release may have replaced this PR while the request ran.
                    let open = client.open_pull(&head, &base).map_err(forge_error)?;
                    if open.as_ref().map(|p| p.number) != Some(pr.number)
                        || !snapshot
                            .current(&remote, snapshot.previous.as_ref())
                            .map_err(forge_error)?
                    {
                        continue;
                    }
                    return Err(forge_error(error));
                }
                ("closed", Some(pr.number), snapshot.previous.clone())
            } else {
                ("idle", None, snapshot.previous.clone())
            }
        } else {
            let commit = remote
                .prepare_with_instructions(
                    &snapshot,
                    &edits,
                    promote,
                    signoff.as_deref(),
                    &commands.instructions,
                )
                .map_err(forge_error)?;
            if !snapshot.publish(&remote, &commit).map_err(forge_error)? {
                continue;
            }
            let body = pull_body(bumpthis_forge::MANAGED_MARKER, &notes);
            let number = match pull {
                Some(pr) => {
                    if pr.body != body {
                        client
                            .apply(&[Change::PullRequest {
                                head: head.clone(),
                                base: base.clone(),
                                title: title.clone(),
                                body,
                            }])
                            .map_err(forge_error)?;
                    }
                    pr.number
                }
                None => match client.create_pull(&head, &base, &title, &body) {
                    Ok(pr) => pr.number,
                    Err(err) => {
                        if client
                            .open_pull(&head, &base)
                            .map_err(forge_error)?
                            .is_some()
                            || !snapshot
                                .current(&remote, Some(&commit))
                                .map_err(forge_error)?
                        {
                            continue;
                        }
                        return Err(forge_error(err));
                    }
                },
            };
            ("open", Some(number), Some(commit))
        };
        let PullObservation::Current(visible) = observe(expected.as_ref())? else {
            continue;
        };
        // A simultaneous close/create may have won between the Git and API writes.
        let expected_number = if state == "open" { number } else { None };
        if visible.map(|pr| pr.number) != expected_number {
            continue;
        }
        if let Some(number) = number
            && !commands.replies.is_empty()
        {
            let discussion = client.discussion(number).map_err(forge_error)?;
            for reply in &commands.replies {
                discussion.reply(reply).map_err(forge_error)?;
            }
        }
        if json {
            crate::output::success(
                "release-pr",
                serde_json::json!({"state":state,"number":number,"target":snapshot.target.as_str(),"branch":head.as_str()}),
            );
        } else if let Some(n) = number {
            println!("Release pull request #{n} is {state}.");
        } else {
            println!("No release pending.");
        }
        return Ok(());
    }
    Err(Diagnostic::new(
        "release.concurrent_update",
        "Release state changed during reconciliation.",
        "Retry against the current target and managed head.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_changelog_is_cut_at_a_line_within_the_body_limit() {
        let entry = format!("- {}", "ä".repeat(98));
        let notes = [format!(
            "# 1.0.0 (2026-02-03)\n\n{}",
            [entry.as_str(); 400].join("\n")
        )];
        let body = pull_body("Managed.", &notes);
        assert!(body.starts_with("# 1.0.0 (2026-02-03)\n\n- ä"));
        assert!(body.chars().count() < BODY_LIMIT + 100);
        let body = body.strip_suffix("\n\n---\n\nManaged.").unwrap();
        let (entries, hint) = body.rsplit_once("\n\n").unwrap();
        assert!(entries.ends_with(&entry));
        assert!(hint.contains("remaining entries"));
    }
}
