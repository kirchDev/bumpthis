mod closing;
mod comments;
pub(crate) mod direct;
mod integration;
mod notifications;
mod preview;
pub(crate) use preview::preview;
pub(crate) mod promotion;
pub(crate) mod publish_preview;
pub(crate) mod registry;
mod verification;

use crate::{
    prediction::linked::release_plan,
    release_pr::{Connection, forge_error, plan::destinations},
};
use bumpthis_config::{Config, version_files};
use bumpthis_core::{Diagnostic, ReleaseVersion, UtcDate};
use bumpthis_forge::{
    Branch, Capability, IntegratedRelease, ObjectId, PublicationMode, ReleasePulls, ReleaseText,
    Tag,
};
use bumpthis_git::{RootFile, TagFormat, manifest_sources, read_root_files};
use std::{collections::BTreeMap, path::Path};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    connection: Connection,
    /// Number of the merged managed release pull request.
    #[arg(long)]
    pr: u64,
    /// Confirm publication of a promotion from this merged candidate PR.
    #[arg(
        long,
        value_name = "CANDIDATE_PR",
        conflicts_with = "github_release_only"
    )]
    promote: Option<u64>,
    /// Resend notifications only to these configured targets. Repeat to select more.
    #[arg(long, value_name = "TARGET")]
    resend: Vec<String>,
    /// Leave configured packages for separate registry jobs.
    #[arg(long, conflicts_with_all = ["packages_only", "resend", "github_release_only"])]
    defer_packages: bool,
    /// Verify the published release and upload packages only to this registry.
    #[arg(long, value_enum, conflicts_with_all = ["resend", "github_release_only"])]
    packages_only: Option<registry::Target>,
    /// Verify the public releases and packages, then fast-forward integration branches only.
    #[arg(long, conflicts_with_all = ["packages_only", "defer_packages", "resend"])]
    integration_branches_only: bool,
    /// Allow publication or the requested integration branch updates.
    #[arg(long)]
    pub(crate) write: bool,
    /// Show the ordered plan without making changes.
    #[arg(long, conflicts_with = "write")]
    pub(crate) dry_run: bool,
}

fn invalid(message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(
        "release.invalid_merge",
        message,
        "Check the managed pull request, its versions and dated changelog sections.",
    )
}

fn changelog(root: &Path, rev: &str, path: &str) -> Result<String, Diagnostic> {
    match read_root_files(root, rev, &[path])?.remove(path) {
        None => Ok(String::new()),
        Some(RootFile::Regular(bytes)) => String::from_utf8(bytes)
            .map_err(|_| invalid(format!("Invalid UTF-8 changelog at '{path}'."))),
        _ => Err(invalid(format!(
            "Expected a regular changelog at '{path}'."
        ))),
    }
}

#[derive(Eq, PartialEq)]
struct Section {
    path: String,
    date: String,
    version: ReleaseVersion,
    markdown: String,
}

impl Section {
    /// Forge release notes without the changelog header. The release already
    /// shows its version and date.
    fn body(&self, custom_layout: bool) -> &str {
        self.markdown.split_once('\n').map_or("", |(_, entries)| {
            if custom_layout {
                entries.strip_prefix('\n').unwrap_or(entries)
            } else {
                entries.trim_start_matches('\n')
            }
        })
    }
}

/// Parse the full header written by release-pr. Other Markdown headings can
/// appear verbatim inside a component's release notes.
fn section_header<'a>(
    text: &'a str,
    config: &Config,
    names: &'a [String],
) -> Option<(&'a str, ReleaseVersion, String)> {
    let line = text.lines().next()?.strip_prefix("# ")?;
    let (label, date) = line.strip_suffix(')')?.rsplit_once(" (")?;
    let (name, version) = if config.changelog_aggregation.is_some() {
        label.rsplit_once(' ').unwrap_or((".", label))
    } else {
        (names.first()?.as_str(), label)
    };
    if !names.iter().any(|n| n == name) {
        return None;
    }
    let scheme = config.release_scheme(config.components.get(name));
    let version = ReleaseVersion::parse_for_scheme(version, scheme)?;
    let date = bumpthis_config::changelog::read_date(date, config.changelog_date_format(name))?;
    date.parse::<UtcDate>().ok()?;
    Some((name, version, date))
}

fn sections(
    snapshot: &IntegratedRelease,
    config: &Config,
) -> Result<BTreeMap<String, Section>, Diagnostic> {
    let mut by_path = BTreeMap::<String, Vec<String>>::new();
    for (name, path) in destinations(config)? {
        by_path.entry(path).or_default().push(name);
    }
    let mut sections = BTreeMap::new();
    let integrated = snapshot.commit.as_str();
    let prior = format!("{integrated}^1");
    for (path, names) in by_path {
        let old = changelog(snapshot.path(), &prior, &path)?;
        let merged = changelog(snapshot.path(), integrated, &path)?;
        if merged == old {
            continue;
        }
        let malformed = || {
            invalid(format!(
                "Expected newly prepended dated release sections in '{path}'."
            ))
        };
        let mut added =
            crate::release_pr::changelog::added_sections(&old, &merged).ok_or_else(malformed)?;
        while !added.is_empty() {
            let (name, version, date) =
                section_header(added, config, &names).ok_or_else(malformed)?;
            // A private changelog has exactly one new section. A shared file
            // separates its components with a blank line and a dated header.
            let boundary = if names.len() == 1 {
                None
            } else {
                added.match_indices("\n\n# ").find_map(|(at, _)| {
                    section_header(&added[at + 2..], config, &names).map(|_| at)
                })
            };
            let (section, rest) = match boundary {
                Some(at) => (&added[..at + 1], &added[at + 2..]),
                None => (added, ""),
            };
            if snapshot.promotion.is_none()
                && crate::release_pr::plan::latest_section_version(
                    snapshot.path(),
                    &prior,
                    &path,
                    &old,
                    config,
                    name,
                )?
                .and_then(|v| v.candidate_base())
                .is_some_and(|base| base.as_str() == version.as_str())
            {
                return Err(invalid(
                    "The stable release must identify its verified candidate PR.",
                ));
            }
            if sections
                .insert(
                    name.to_owned(),
                    Section {
                        path: path.clone(),
                        date,
                        version,
                        markdown: section.to_owned(),
                    },
                )
                .is_some()
            {
                return Err(malformed());
            }
            added = rest;
        }
    }
    if sections.is_empty() {
        return Err(invalid(
            "Merged release contains no new dated changelog section.",
        ));
    }
    Ok(sections)
}

#[derive(Eq, PartialEq)]
struct Publication {
    attachments: Vec<String>,
    draft: bool,
    major_tag: Option<Tag>,
    name: String,
    tag: Tag,
    title: String,
    body: String,
    latest: Option<bool>,
    section: Section,
    version_targets: Vec<bumpthis_core::TargetVersion>,
}

impl Publication {
    fn text(&self) -> ReleaseText<'_> {
        ReleaseText {
            title: &self.title,
            body: &self.body,
            latest: self.latest,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FastForward {
    Disabled,
    Maintenance,
    Deferred,
    Enabled,
}

/// Follow-up settings from the revision that governed the release.
struct FollowUp {
    comment: bool,
    /// Unset closes issues where that is possible and stays silent elsewhere.
    close: Option<bool>,
    fast_forward: FastForward,
    integration_branches: Vec<String>,
}

struct Publications {
    after_publication: Option<bumpthis_config::ReleaseCommand>,
    follow_up: FollowUp,
    verification: bumpthis_config::Verification,
    notifications: notifications::Targets,
    releases: Vec<Publication>,
    packages: registry::Packages,
}

fn release_versions(releases: &[Publication]) -> crate::release_commands::Versions {
    releases
        .iter()
        .map(|p| (p.name.clone(), p.section.version.to_string()))
        .collect()
}

fn publications(
    client: &dyn ReleasePulls,
    snapshot: &IntegratedRelease,
    base: &Branch,
    github_release_only: bool,
) -> Result<Publications, Diagnostic> {
    let root = snapshot.path();
    // Discovery and tag formats come from the release PR's original base.
    let load = if github_release_only {
        bumpthis_config::load_github_release_at_revision
    } else {
        bumpthis_config::load_at_revision
    };
    let config = load(root, snapshot.parent.as_str())?;
    if let Some(command) = &config.release_commands.before_commit {
        snapshot
            .verify_command_paths(&command.paths)
            .map_err(forge_error)?;
    }
    if client.bitbucket_cloud().is_some()
        && (config.draft
            || config.components.values().any(|c| c.draft)
            || !config.verification.artifacts.is_empty())
    {
        return Err(invalid(
            "Bitbucket Cloud releases do not support drafts or verified artifacts.",
        ));
    }
    if config.api_minimum || config.components.values().any(|c| c.api_minimum) {
        snapshot.require_checked_base().map_err(forge_error)?;
    }
    let sections = sections(snapshot, &config)?;
    let groups = release_plan(&config, |name| {
        sections.get(name).map(|s| s.version.as_str())
    })?;
    let mut linked: BTreeMap<_, _> = groups
        .into_iter()
        .flat_map(|group| group.members)
        .map(|member| (member.component, member.tag))
        .collect();
    let component_versions = sections
        .iter()
        .map(|(name, section)| (name.clone(), section.version.clone()))
        .collect();
    let mut pending = BTreeMap::new();
    version_files::plan_release_version_files(
        root,
        snapshot.commit.as_str(),
        snapshot.parent.as_str(),
        &config,
        &component_versions,
        &mut BTreeMap::new(),
        &mut pending,
    )?;
    if let Some(path) = pending.keys().next() {
        return Err(invalid(format!(
            "Merged version file '{path}' disagrees with the dated release notes."
        )));
    }
    let mut targets = crate::version_targets::ManifestVersions::default();
    let mut releases = Vec::new();
    let mut packages = BTreeMap::new();
    for (name, section) in sections {
        let version_targets = bumpthis_config::version_targets::assess(
            root,
            snapshot.commit.as_str(),
            &config,
            &name,
            &section.version,
            false,
        )?;
        bumpthis_config::version_targets::require_valid(&version_targets)?;
        let component = config.components.get(&name);
        let scheme = crate::repository::version_scheme(&config, component);
        let implementation = config.release_scheme(component);
        let template = component.map_or(&config.tag_template, |c| &c.tag_template);
        let format = TagFormat::for_component(component.map(|_| name.as_str()), Some(template))?;
        let stable = implementation.parse_stable(section.version.as_str());
        if stable.is_none()
            && implementation
                .candidate_parts(section.version.as_str())
                .is_none()
        {
            return Err(invalid(format!(
                "Release version {} for '{name}' is outside the {} scheme.",
                section.version,
                scheme.as_str(),
            )));
        }
        let newer = match &stable {
            Some(version) => {
                bumpthis_git::newer_releases_for_scheme(root, &format, version, scheme)?
            }
            None => Vec::new(),
        };
        let major_tag = if component.map_or(config.major_tag, |c| c.major_tag)
            && let Some(stable) = &stable
            && implementation.major_identifier(stable) != stable.as_str()
            && !newer.iter().any(|other| {
                implementation.major_identifier(other) == implementation.major_identifier(stable)
            }) {
            let major = implementation.major_identifier(stable);
            let alias = format.tag(major);
            for (other, settings) in &config.components {
                if other == &name {
                    continue;
                }
                let other_format =
                    TagFormat::for_component(Some(other), Some(&settings.tag_template))?;
                if let Some(text) = other_format.version_text(&alias)
                    && (ReleaseVersion::parse_for_scheme(
                        text,
                        config.release_scheme(Some(settings)),
                    )
                    .is_some()
                        || (settings.major_tag
                            && !text.is_empty()
                            && text.bytes().all(|b| b.is_ascii_digit())))
                {
                    return Err(invalid(format!(
                        "Major tag '{alias}' collides with the tag namespace for '{other}'."
                    )));
                }
            }
            Some(Tag::new(&alias).map_err(forge_error)?)
        } else {
            None
        };
        let tag = match linked.remove(&name) {
            Some(tag) => tag,
            None => format.tag(section.version.as_str()),
        };
        let tag = Tag::new(&tag).map_err(forge_error)?;
        let title = match component {
            None => tag.as_str().to_owned(),
            Some(_) if config.components.len() == 1 => format!("v{}", section.version.as_str()),
            Some(_) => format!("{name} v{}", section.version.as_str()),
        };
        let custom_layout = config.changelog.changelog_template.is_some()
            || component.is_some_and(|c| c.changelog.changelog_template.is_some());
        let mut body = section.body(custom_layout).to_owned();
        let line = section.version.candidate_base().or_else(|| stable.clone());
        if let Some(version) = &line
            && let Some(previous) = bumpthis_git::previous_release_tag_for_scheme(
                root,
                snapshot.parent.as_str(),
                &format,
                version,
                scheme,
            )?
            && let Some(url) = client.compare_url(&Tag::new(&previous).map_err(forge_error)?, &tag)
        {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(&format!(
                "**Full changes:** [{previous}...{}]({url})\n",
                tag.as_str()
            ));
        }
        let latest = config
            .latest_release
            .as_ref()
            .map(|main| *main == name && stable.is_some() && newer.is_empty());
        let manifests =
            version_files::release_manifests(root, snapshot.commit.as_str(), &config, &name)?;
        if let Some(target) = config.publish.get(&name) {
            let manifest = registry::manifest(&name, target, &manifests)?;
            packages.insert(
                name.clone(),
                (manifest, section.version.clone(), target.clone()),
            );
        }
        for manifest in manifests {
            let platform = bumpthis_config::version_targets::manifest_target_at(
                root,
                snapshot.commit.as_str(),
                &manifest,
            )?;
            targets.insert(manifest, platform, &section.version, &version_targets)?;
        }
        releases.push(Publication {
            attachments: config.attachments.get(&name).cloned().unwrap_or_default(),
            draft: component.map_or(config.draft, |c| c.draft),
            major_tag,
            name,
            tag,
            title,
            body,
            latest,
            section,
            version_targets,
        });
    }
    let formats = targets
        .versions
        .keys()
        .filter_map(|path| path.rsplit('/').next())
        .collect();
    let sources = manifest_sources(root, snapshot.commit.as_str(), &formats)?;
    let discrepancies = version_files::plan_target_versions(
        &sources,
        &targets.versions,
        None,
        &BTreeMap::new(),
        &targets.python,
        &config.dependency_update_exclusions,
    )?;
    if let Some(path) = discrepancies.keys().next() {
        return Err(invalid(format!(
            "Merged manifest '{path}' disagrees with the dated release notes."
        )));
    }
    let packages = registry::plan(
        root,
        snapshot.commit.as_str(),
        snapshot.parent.as_str(),
        &config,
        packages,
        &sources,
        release_versions(&releases),
    )?;
    let fast_forward = if !config.fast_forward_integration_branches {
        FastForward::Disabled
    } else if config.branch_line(base.as_str())?.is_some() {
        FastForward::Maintenance
    } else {
        FastForward::Enabled
    };
    Ok(Publications {
        after_publication: config.release_commands.after_publication,
        follow_up: FollowUp {
            comment: config.release_comments,
            close: config.close_released_issues,
            fast_forward,
            integration_branches: config.integration_branches,
        },
        verification: config.verification,
        releases,
        packages,
        notifications: config.notifications,
    })
}

pub fn run(
    args: Args,
    json: bool,
    runner: Option<crate::ci_output::Provider>,
) -> Result<(), Diagnostic> {
    if !args.write {
        return Err(Diagnostic::new(
            "release.opt_in",
            "Publishing a release requires explicit opt-in.",
            "Pass --write to publish the verified release.",
        ));
    }
    let client = args.connection.client().map_err(forge_error)?;
    let mut release = VerifiedRelease::load(
        client.as_ref(),
        &args.connection,
        args.pr,
        args.promote,
        args.resend,
        args.integration_branches_only,
        None,
    )?;
    release.select_packages(client.as_ref(), args.defer_packages, args.packages_only)?;
    if args.integration_branches_only {
        release.integration_only(client.as_ref(), None)?;
    } else if args.packages_only.is_some() {
        release.verify_published(client.as_ref())?;
        release.packages.publish(&release.repo, true)?;
    } else {
        return publish(client.as_ref(), &release, json, runner);
    }
    if json {
        let mut data = release.result();
        if let Some(target) = args.packages_only {
            data["registry"] = serde_json::json!(target);
        }
        let document = crate::output::success_document("release", data);
        if let Some(provider) = runner {
            provider.release_result(&document)?;
        }
        println!("{document}");
    }
    Ok(())
}

fn publish(
    client: &dyn ReleasePulls,
    release: &VerifiedRelease,
    json: bool,
    runner: Option<crate::ci_output::Provider>,
) -> Result<(), Diagnostic> {
    let (notifications, urls) = release.publish_forge(client)?;
    if !json {
        notifications.print(release.number.is_some());
    }
    if client.bitbucket_cloud().is_none() && release.resend.is_empty() {
        release
            .packages
            .publish(&release.repo, true)
            .inspect_err(|_| {
                if json {
                    notifications.print(release.number.is_some());
                }
            })?;
    }
    if release.resend.is_empty() {
        release.finish_publication(client, &urls)?;
    }
    if release.number.is_none() && !release.waiting_for_drafts(urls.len()) {
        client
            .git_remote()
            .map_err(forge_error)?
            .finish_direct(&release.base, &release.repo)
            .map_err(forge_error)?;
    }
    if json {
        let mut data = release.result();
        data["notifications"] = serde_json::json!(notifications);
        let document = crate::output::success_document("release", data);
        if let Some(provider) = runner {
            provider.release_result(&document)?;
        }
        println!("{document}");
    } else {
        let tags: Vec<_> = release.tags().map(Tag::as_str).collect();
        println!(
            "Released {} at {}.",
            tags.join(", "),
            release.repo.commit.as_str()
        );
    }
    Ok(())
}

pub(crate) struct VerifiedRelease {
    after_publication: Option<bumpthis_config::ReleaseCommand>,
    follow_up: FollowUp,
    number: Option<u64>,
    base: Branch,
    verification: bumpthis_config::Verification,
    pub notifications: notifications::Targets,
    resend: Vec<String>,
    pub repo: IntegratedRelease,
    head: ObjectId,
    releases: Vec<Publication>,
    packages: registry::Packages,
}

impl VerifiedRelease {
    fn result(&self) -> serde_json::Value {
        let tags: Vec<_> = self.tags().map(Tag::as_str).collect();
        let commit = self.repo.commit.as_str();
        let releases: Vec<_> = self.releases.iter().map(|p| serde_json::json!({
            "component": p.name, "version": p.section.version.as_str(), "tag": p.tag.as_str()
        })).collect();
        let mut data = serde_json::json!({
            "number": self.number, "commit": commit, "tags": tags, "releases": releases,
        });
        let version_targets: Vec<_> = self
            .releases
            .iter()
            .flat_map(|p| &p.version_targets)
            .collect();
        if !version_targets.is_empty() {
            data["versionTargets"] = serde_json::json!(version_targets);
        }
        data
    }

    fn select_packages(
        &mut self,
        client: &dyn ReleasePulls,
        defer: bool,
        target: Option<registry::Target>,
    ) -> Result<(), Diagnostic> {
        if !defer && target.is_none() {
            return Ok(());
        }
        if client.bitbucket_cloud().is_some() || self.after_publication.is_some() {
            return Err(invalid(
                "Separate package jobs do not support Bitbucket Cloud or after-publication commands.",
            ));
        }
        if defer && self.follow_up.fast_forward == FastForward::Enabled {
            self.follow_up.fast_forward = FastForward::Deferred;
        }
        self.packages.select(target)
    }

    fn verify_published(&self, client: &dyn ReleasePulls) -> Result<(), Diagnostic> {
        for item in &self.releases {
            let record = verification::reconcile(
                client,
                &self.repo,
                item,
                &self.verification,
                PublicationMode::VerifyOnly,
            )?;
            if record.draft {
                return Err(invalid("Publish the draft before starting a registry job."));
            }
        }
        Ok(())
    }

    pub fn load(
        client: &dyn ReleasePulls,
        connection: &Connection,
        number: u64,
        promote: Option<u64>,
        resend: Vec<String>,
        integration_branches_only: bool,
        mut preview: Option<&mut crate::dry_run::Plan>,
    ) -> Result<Self, Diagnostic> {
        use Capability::{PullRequestMetadata, ReleaseCreate, ReleaseLookup};
        let base = &Branch::new(&connection.target).map_err(forge_error)?;
        let required: &[_] = if integration_branches_only {
            &[PullRequestMetadata]
        } else if client.bitbucket_cloud().is_some() {
            &[PullRequestMetadata, Capability::TagCreate]
        } else if !resend.is_empty() || client.package_registry().is_some() {
            // GitLab checks writes after inspecting the actual publication. Registry-only
            // jobs and resends stop at verification and need no forge write permissions.
            &[PullRequestMetadata, ReleaseLookup]
        } else {
            &[PullRequestMetadata, ReleaseLookup, ReleaseCreate]
        };
        crate::dry_run::Plan::capabilities(client, required, preview.as_deref_mut())?;
        let pull = client.merged_pull(number, base).map_err(forge_error)?;
        if let Some(plan) = preview.as_deref_mut() {
            plan.revision = Some(pull.integrated.as_str().into());
        }
        let repo = client
            .git_remote()
            .map_err(forge_error)?
            .integrated_release(base, &pull)
            .map_err(forge_error)?;
        let release = Self::from_commit(
            client,
            base,
            repo,
            pull.head,
            Some(number),
            resend,
            connection.github_release_only,
        )?;
        promotion::verify(
            client,
            base,
            &release.repo,
            promote,
            &release.releases[0].section.date,
            preview,
        )?;
        Ok(release)
    }

    fn from_commit(
        client: &dyn ReleasePulls,
        base: &Branch,
        repo: IntegratedRelease,
        head: ObjectId,
        number: Option<u64>,
        resend: Vec<String>,
        github_release_only: bool,
    ) -> Result<Self, Diagnostic> {
        let Publications {
            after_publication,
            follow_up,
            verification,
            releases,
            packages,
            notifications,
        } = publications(client, &repo, base, github_release_only)?;
        Ok(Self {
            after_publication,
            follow_up,
            number,
            base: base.clone(),
            repo,
            head,
            verification,
            notifications,
            resend,
            releases,
            packages,
        })
    }

    fn publication_command(
        &self,
        public_releases: usize,
    ) -> Option<&bumpthis_config::ReleaseCommand> {
        self.after_publication
            .as_ref()
            .filter(|_| self.resend.is_empty() && public_releases == self.releases.len())
    }

    pub fn finish_publication(
        &self,
        client: &dyn ReleasePulls,
        urls: &[Option<String>],
    ) -> Result<(), Diagnostic> {
        if let Some(command) = self.publication_command(urls.len()) {
            crate::release_commands::after_publication(
                self.repo.path(),
                self.repo.commit.as_str(),
                command,
                &release_versions(&self.releases),
            )?;
        }
        self.fast_forward(client, urls.len(), None);
        self.comment(client, urls);
        Ok(())
    }

    pub fn has_packages(&self) -> bool {
        !self.packages.is_empty()
    }

    pub fn tags(&self) -> impl Iterator<Item = &Tag> {
        self.releases.iter().map(|p| &p.tag)
    }

    pub fn same_forge_release(&self, other: &Self) -> bool {
        self.repo.commit == other.repo.commit
            && self.head == other.head
            && self.releases == other.releases
    }

    fn public_and_stable(&self, public_releases: usize) -> bool {
        public_releases == self.releases.len()
            && self
                .releases
                .iter()
                .all(|p| p.section.version.candidate_base().is_none())
    }

    fn follow_up(&self, client: &dyn ReleasePulls, public_releases: usize) -> comments::Tasks {
        if self.public_and_stable(public_releases) {
            self.follow_up.tasks(client)
        } else {
            comments::Tasks::default()
        }
    }

    fn comment(&self, client: &dyn ReleasePulls, urls: &[Option<String>]) {
        let tasks = self.follow_up(client, urls.len());
        if let Some(reason) = tasks.closing_unavailable {
            eprintln!("Released issues stay open: {reason}.");
        }
        if tasks.any()
            && let Err(error) = comments::run(self, client, tasks, comments::Mode::Publish(urls))
        {
            eprintln!("Release comments: {error}");
        }
    }

    pub fn publish_forge(
        &self,
        client: &dyn ReleasePulls,
    ) -> Result<(notifications::Report, Vec<Option<String>>), Diagnostic> {
        let mode = if self.resend.is_empty() {
            PublicationMode::Publish
        } else {
            for name in &self.resend {
                if !self.notifications.contains_key(name) {
                    return Err(Diagnostic::new(
                        "release.notification_target",
                        format!("Unknown notification target '{name}'."),
                        "Choose a target from the release configuration.",
                    ));
                }
            }
            eprintln!(
                "Resending may duplicate messages if an earlier delivery had an unknown outcome."
            );
            PublicationMode::VerifyOnly
        };
        if self.releases.iter().any(|p| {
            p.draft
                || self.verification.artifacts.contains_key(&p.name)
                || (!p.attachments.is_empty()
                    && client.package_registry().is_none()
                    && client.bitbucket_cloud().is_none())
        }) {
            client
                .require(&[Capability::DraftAssets])
                .map_err(forge_error)?;
        }
        let mut modes = vec![mode; self.releases.len()];
        if mode == PublicationMode::Publish {
            verification::snapshot_inputs(&self.repo, &self.releases, &self.verification)?;
            if client.package_registry().is_some() {
                // Check the entire batch against the exact files that will be uploaded.
                let mut plan = crate::dry_run::Plan::default();
                for (item, mode) in self.releases.iter().zip(&mut modes) {
                    preview::publication(
                        client,
                        &self.repo,
                        self.repo.commit.as_str(),
                        item,
                        &self.verification,
                        preview::Inspection::GitLabWrite(mode),
                        &mut plan,
                    )?;
                }
                if let Some(reason) = plan.blocker() {
                    return Err(Diagnostic::new(
                        "release.preflight",
                        reason,
                        "Resolve the publication blocker and retry the release.",
                    ));
                }
            }
        }
        // Each publisher visits the tags in the same order. Only the creator of the
        // last tag missing from its initial snapshot can complete the batch.
        let existing_tags = if client.bitbucket_cloud().is_some()
            && mode == PublicationMode::Publish
            && !self.notifications.is_empty()
        {
            bumpthis_git::reachable_tags_at(self.repo.path(), self.repo.commit.as_str())?
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>()
        } else {
            Default::default()
        };
        let mut records = Vec::new();
        for (publication, action) in self.releases.iter().zip(modes) {
            let record = verification::reconcile(
                client,
                &self.repo,
                publication,
                &self.verification,
                action,
            )?;
            if mode == PublicationMode::Publish
                && let Some(alias) = &publication.major_tag
            {
                client
                    .git_remote()
                    .map_err(forge_error)?
                    .move_major_tag(&self.repo, alias)
                    .map_err(forge_error)?;
            }
            if !record.draft {
                records.push((&publication.tag, record));
            }
        }
        if client.bitbucket_cloud().is_some() {
            self.packages
                .publish(&self.repo, mode == PublicationMode::Publish)?;
        }
        let completed = records
            .iter()
            .rfind(|(tag, _)| !existing_tags.contains(tag.as_str()))
            .is_some_and(|(_, record)| record.created);
        let urls = records.iter().map(|(_, r)| r.notes_url.clone()).collect();
        Ok((
            notifications::dispatch(&self.notifications, &records, completed, &self.resend),
            urls,
        ))
    }
}
