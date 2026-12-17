use serde_json::{Value, json};
use std::process::ExitCode;

use crate::{lint::print_warning, prediction::ForecastArgs, repository::report_import};
use bumpthis_core::{Bump, Diagnostic, Location, RevertTarget, Rule};
use bumpthis_git::{CommitKind, TagFormat, reachable_tags};

pub fn run(args: ForecastArgs, json: bool) -> Result<ExitCode, Diagnostic> {
    Ok(inspect(args, true)?.print(json))
}

pub fn document(args: ForecastArgs) -> Result<Value, Value> {
    inspect(args, false)
        .map(|report| report.document())
        .map_err(|error| crate::output::failure_document("doctor", &error))
}

fn inspect(args: ForecastArgs, check_forge: bool) -> Result<Report, Diagnostic> {
    let ForecastArgs {
        repository: args,
        build,
    } = args;
    let mut report = Report::default();
    let preview = match bumpthis_config::load_preview_from(
        &args.path,
        args.config_source.as_deref(),
    )
    .and_then(|preview| {
        report_import(&preview.config, args.component.as_deref())?;
        Ok(preview)
    }) {
        Ok(preview) => preview,
        Err(mut finding)
            if matches!(
                finding.code,
                "config.discovery_failed"
                    | "config.ambiguous_tag_family"
                    | "config.unsupported_setting"
                    | "config.invalid_document"
                    | "config.invalid_setting"
                    | "config.invalid_encoding"
                    | "config.multiple_files"
                    | "config.non_regular_file"
                    | "git.invalid_tag_template"
                    | "git.colliding_tag_namespaces"
            ) =>
        {
            finding
                .message
                .push_str(" Release settings cannot be applied.");
            report.findings.push(finding);
            if bumpthis_git::is_shallow_repository(&args.path)? {
                report.findings.push(Diagnostic::new(
                    "doctor.shallow_checkout",
                    "This checkout omits history. With invalid release settings, coverage of the release range cannot be verified.",
                    "Run `git fetch --unshallow --tags` to obtain complete history and tags.",
                ).at(Location::Repository(args.path.display().to_string())));
            }
            report.unavailable.push("Tag format, unreleased commit messages and version bump require valid release settings.");
            return Ok(report);
        }
        Err(error) => return Err(error),
    };
    report
        .information
        .extend(preview.config.detection.iter().cloned());
    if !preview.config.plugins.is_empty() {
        let root = bumpthis_git::worktree_root(&args.path)?;
        for (name, plugin) in &preview.config.plugins {
            let verified = if plugin.kind == bumpthis_config::plugins::PluginKind::CommitRules {
                preview.config.commit_rules().map(drop)
            } else {
                plugin.verified_bytes(name, &root, None).map(drop)
            };
            match verified {
                Ok(_) => report.information.push(format!("Plugin {name} verified.")),
                Err(error) => report.findings.push(error),
            }
        }
    }
    let (format, component) = args.select(&preview.config, "doctor")?;
    let scheme = crate::repository::version_scheme(&preview.config, component);
    let mut formats = preview
        .config
        .components
        .iter()
        .map(|(name, c)| {
            TagFormat::for_component(Some(name), Some(&c.tag_template))
                .map(|format| (format, c.version_scheme))
        })
        .collect::<Result<Vec<_>, _>>()?;
    formats.push((
        TagFormat::for_component(None, Some(&preview.config.tag_template))?,
        preview.config.version_scheme,
    ));
    for tag in reachable_tags(&args.path)? {
        let major_alias = component.map_or(preview.config.major_tag, |c| c.major_tag)
            && format
                .version_text(&tag)
                .is_some_and(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()));
        if !major_alias
            && !formats
                .iter()
                .any(|(f, scheme)| f.version_for_scheme(&tag, *scheme).is_some())
            && let Some(finding) = format.unexpected_tag_for_scheme(&tag, scheme)
        {
            report.findings.push(finding);
        }
    }
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    let line = match args.maintenance.resolve(&args.path, &preview.config) {
        Ok(line) => line,
        Err(finding)
            if matches!(
                finding.code,
                "release.detached_head" | "config.conflicting_lines"
            ) =>
        {
            report.unavailable_range(finding);
            return Ok(report);
        }
        Err(error) => return Err(error),
    };
    match crate::prediction::selected_prediction(
        &args,
        &preview.config,
        &format,
        component,
        line.as_ref(),
        false,
        &build,
    ) {
        Ok(prediction) => {
            report
                .findings
                .extend(prediction.ignored_tag_warnings().cloned());
            if let Err(finding) = prediction.check_line(line.as_ref()) {
                report.findings.push(finding);
            }
            if check_forge && let Some(hub) = crate::notes::github(&args.path) {
                report.check_forge_blocks(&hub, &prediction.state);
            }
            if let (Some(release), Some(target)) =
                (&prediction.state.last_release, &prediction.state.target)
            {
                match bumpthis_config::version_files::version_drift(
                    &bumpthis_git::worktree_root(&args.path)?,
                    &target.id,
                    true,
                    &preview.config,
                    component,
                    release,
                ) {
                    Ok(findings) => report.findings.extend(findings),
                    Err(finding) => report.findings.push(finding),
                }
            }
            match crate::version_targets::assess_prediction(
                &args.path,
                &preview.config,
                component.map_or(".", |c| c.name.as_str()),
                &prediction,
            ) {
                Ok(targets) => {
                    report
                        .findings
                        .extend(targets.iter().filter_map(|t| t.blocker.clone()));
                    report.version_targets = targets;
                }
                Err(finding) => report.findings.push(finding),
            }
            report.check_range(prediction);
        }
        Err(finding)
            if matches!(
                finding.code,
                "release.invalid_override" | "release.invalid_correction" | "changeset.invalid"
            ) =>
        {
            report.findings.push(finding);
        }
        Err(finding) if finding.code.starts_with("plugin.") => {
            if !report.findings.contains(&finding) {
                report.findings.push(finding);
            }
            report
                .unavailable
                .push("Version prediction requires a working commit rule plugin.");
        }
        Err(mut finding)
            if matches!(
                finding.code,
                "git.incomplete_history" | "git.ambiguous_release" | "git.no_release_in_line"
            ) =>
        {
            finding
                .message
                .push_str(". The unreleased range cannot be determined.");
            report.unavailable_range(finding);
        }
        Err(error) => return Err(error),
    }
    Ok(report)
}

#[derive(Default)]
struct Report {
    findings: Vec<Diagnostic>,
    version_targets: Vec<bumpthis_core::TargetVersion>,
    information: Vec<String>,
    unavailable: Vec<&'static str>,
}

impl Report {
    fn unavailable_range(&mut self, finding: Diagnostic) {
        self.findings.push(finding);
        self.unavailable
            .push("Unreleased commit messages and version bump require a known release range.");
    }

    fn check_range(&mut self, prediction: crate::prediction::Prediction) {
        let mut overrides = prediction.overrides;
        self.information.append(&mut overrides.evidence);
        if overrides.conflict {
            self.findings.push(Diagnostic::new(
                "doctor.conflicting_release_as",
                format!(
                    "Conflicting Release-As values. Selected {}.",
                    overrides.forced.as_ref().unwrap().version
                ),
                "Revert the obsolete override or align the Release-As values.",
            ));
        }
        let state = prediction.state;
        self.findings.extend(state.corrections.findings);
        if state.last_release.is_none() {
            self.information
                .push("No matching release tag. The next release is a first release.".into());
        }
        let report = prediction.report;
        if prediction.bump == Bump::None {
            self.information
                .push("The unreleased range produces no bump under the configured rules.".into());
        }
        for (commit, decision) in state.commits.into_iter().zip(report.commits) {
            let cancelled_unresolved = decision.rule == Rule::Cancelled
                && decision.cancelled_by.is_some()
                && matches!(commit.revert, Some(RevertTarget::Unresolved))
                && matches!(
                    commit.kind,
                    CommitKind::Ordinary
                        | CommitKind::Merge {
                            resolution_change: true
                        }
                )
                && decision
                    .commit
                    .as_ref()
                    .is_ok_and(|c| c.kind.eq_ignore_ascii_case("revert"))
                && !overrides.covers_commit(&state.pull_requests, &commit.id);
            if matches!(
                decision.rule,
                Rule::UnresolvedRevert | Rule::UnresolvedRevertType
            ) || cancelled_unresolved
            {
                self.findings.push(
                    Diagnostic::new(
                        "doctor.unresolved_revert",
                        "Cannot resolve the revert target. This revert leaves the original change's release impact unchanged.",
                        "Use the target commit's full ID in the body: `This reverts commit <full id>.` For a merge target, keep the parent recorded by `git revert -m`.",
                    )
                    .at(Location::Commit(commit.id)),
                );
                continue;
            }
            let mut diagnostic = match crate::lint::classification_warning(
                &commit.message,
                decision.commit.as_ref().ok(),
                decision.plugin.is_some(),
            ) {
                Ok(None) => continue,
                Ok(Some(warning)) => warning,
                Err(error) if decision.rule == Rule::NonConventional => error,
                Err(_) => continue,
            };
            diagnostic
                .message
                .push_str(&format!(" Release contribution: {}.", decision.bump));
            self.findings
                .push(diagnostic.at(Location::Commit(commit.id)));
        }
    }

    fn check_forge_blocks(
        &mut self,
        hub: &bumpthis_forge::GitHub,
        state: &bumpthis_git::ReleaseState,
    ) {
        use bumpthis_core::overrides::Blocks;
        use std::collections::BTreeMap;
        let mut pulls = BTreeMap::new();
        for commit in &state.commits {
            let Ok(id) = bumpthis_forge::ObjectId::new(&commit.id) else {
                continue;
            };
            let pull = match hub.merged_pull_details(&id) {
                Ok(Some(pull)) => pull,
                Ok(None) | Err(bumpthis_forge::Error::Http(404)) => continue,
                Err(_) => {
                    self.unavailable
                        .push("PR-body comparison requires readable merged pull request metadata.");
                    return;
                }
            };
            let (body, messages) = pulls
                .entry(pull.number)
                .or_insert_with(|| (Blocks::parse(&pull.body), Vec::new()));
            if body.replacements.is_some() || !body.notes.is_empty() {
                messages.push(Blocks::parse(&commit.message));
            }
        }
        for (number, (body, messages)) in pulls {
            if body.replacements.is_some()
                && !messages.iter().any(|m| m.replacements == body.replacements)
                || body
                    .notes
                    .iter()
                    .any(|note| !messages.iter().any(|m| m.notes.contains(note)))
            {
                self.findings.push(Diagnostic::new("doctor.missing_override_block",
                    format!("Pull request #{number} contains a release block missing from its commits."),
                    "Include the pull request description in the merge or squash message. Only blocks in Git history affect the release."));
            }
        }
    }

    fn document(&self) -> Value {
        let mut data = json!({
            "findings": self.findings,
            "information": self.information,
            "unavailable": self.unavailable,
        });
        if !self.version_targets.is_empty() {
            data["versionTargets"] = json!(self.version_targets);
        }
        crate::output::success_document("doctor", data)
    }

    fn print(&self, json: bool) -> ExitCode {
        if json {
            println!("{}", self.document());
        } else {
            for note in &self.information {
                println!("{note}");
            }
            for target in self.version_targets.iter().filter(|t| t.blocker.is_none()) {
                println!("{}", target.summary());
            }
            for finding in &self.findings {
                print_warning(finding);
            }
            for check in &self.unavailable {
                eprintln!("Unavailable: {check}");
            }
            if self.findings.is_empty() {
                println!("All clear.");
            }
        }
        ExitCode::from(u8::from(!self.findings.is_empty()))
    }
}
