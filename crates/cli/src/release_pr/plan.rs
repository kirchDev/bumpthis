use crate::prediction::{BuildArgs, Prediction, component_predictions};
use bumpthis_config::{Config, version_files};
use bumpthis_core::{
    BuildChannel, CandidateChannel, Diagnostic, ReleaseVersion, StableVersion, UtcDate,
    VersionScheme,
};
use bumpthis_forge::ReleaseSnapshot;
use bumpthis_git::{RootFile, manifest_sources, read_root_files};
use std::{
    collections::BTreeMap,
    path::{Component, Path},
};

fn invalid(message: String) -> Diagnostic {
    Diagnostic::new(
        "release.changelog",
        message,
        "Choose distinct repository-relative changelog paths or set changelog-aggregation = 'by-component' for a shared file.",
    )
}

pub(crate) fn destinations(config: &Config) -> Result<BTreeMap<String, String>, Diagnostic> {
    let mut roots: BTreeMap<_, _> = config
        .components
        .iter()
        .map(|(name, c)| (name.as_str(), c.path.as_path()))
        .collect();
    if roots.is_empty() {
        roots.insert(".", Path::new("."));
    }
    if let Some(name) = config
        .changelog_files
        .keys()
        .find(|name| !roots.contains_key(name.as_str()))
    {
        return Err(invalid(format!("Unknown changelog component '{name}'.")));
    }
    let mut used = std::collections::BTreeSet::new();
    let mut files = BTreeMap::new();
    for (name, root) in roots {
        let path = config
            .changelog_files
            .get(name)
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| root.join("CHANGELOG.md"));
        let mut parts = Vec::new();
        for part in path.components() {
            match part {
                Component::CurDir => (),
                Component::Normal(value)
                    if value
                        .to_str()
                        .is_some_and(|s| !s.eq_ignore_ascii_case(".git") && !s.contains('\\')) =>
                {
                    parts.push(value.to_str().unwrap())
                }
                _ => {
                    return Err(invalid(format!(
                        "Invalid changelog path '{}'.",
                        path.display()
                    )));
                }
            }
        }
        let path = parts.join("/");
        if path.is_empty() {
            return Err(invalid("Empty changelog path.".into()));
        }
        if !used.insert(path.clone()) && config.changelog_aggregation.is_none() {
            return Err(invalid(format!(
                "Shared changelog '{path}' needs an explicit aggregation rule."
            )));
        }
        files.insert(name.into(), path);
    }
    Ok(files)
}

pub(crate) struct Plan {
    pub(super) config: Config,
    pub predictions: BTreeMap<String, Prediction>,
}

fn parse_release_as(requested: &str, scheme: VersionScheme) -> Result<StableVersion, Diagnostic> {
    let implementation = scheme.implementation();
    implementation.parse_stable(requested).ok_or_else(|| {
        Diagnostic::new(
            "release.invalid_override",
            format!("Release-As requires a stable {} version.", scheme.as_str()),
            format!(
                "Use a stable version such as {}.",
                implementation.stable_example()
            ),
        )
    })
}

fn apply_release_as(config: &mut Config, requested: &str) -> Result<(), Diagnostic> {
    // The highest override wins, including any component or inherited configuration.
    let select =
        |configured: Option<&StableVersion>, scheme: VersionScheme| -> Result<_, Diagnostic> {
            let version = parse_release_as(requested, scheme)?;
            Ok(Some(
                configured
                    .filter(|configured| {
                        scheme
                            .implementation()
                            .compare(configured, &version)
                            .is_gt()
                    })
                    .cloned()
                    .unwrap_or(version),
            ))
        };
    for component in config.components.values_mut() {
        component.release_as = select(
            component.release_as.as_ref().or(config.release_as.as_ref()),
            component.version_scheme,
        )?;
    }
    if config.components.is_empty() {
        config.release_as = select(config.release_as.as_ref(), config.version_scheme)?;
    }
    Ok(())
}

pub(super) fn validate_release_as(
    snapshot: &ReleaseSnapshot,
    config: &Config,
    branch: &str,
    requested: &str,
) -> Result<StableVersion, Diagnostic> {
    let mut trial = config.clone();
    apply_release_as(&mut trial, requested)?;
    let line = trial.branch_line(branch)?;
    let (predictions, _) =
        component_predictions(snapshot.path(), &trial, line, None, &BuildArgs::default())?;
    for (name, prediction) in predictions {
        prediction.check_line(line)?;
        if prediction.version.as_ref() != Some(&parse_release_as(requested, prediction.scheme)?) {
            let selected = prediction
                .version
                .as_ref()
                .map_or("no release", StableVersion::as_str);
            return Err(Diagnostic::new(
                "release.invalid_override",
                format!("The prediction for {name} selects {selected}."),
                "Choose the version selected by release history and configuration.",
            ));
        }
    }
    let scheme = config
        .components
        .values()
        .next()
        .map_or(config.version_scheme, |c| c.version_scheme);
    parse_release_as(requested, scheme)
}

impl Plan {
    pub(super) fn load(
        snapshot: &ReleaseSnapshot,
        mut config: Config,
        branch: &str,
        date: Option<&str>,
        channel: Option<&CandidateChannel>,
        commands: &super::commands::Commands,
        mut preview: Option<&mut crate::dry_run::Plan>,
    ) -> Result<Option<Self>, Diagnostic> {
        let root = snapshot.path();
        let target = snapshot.target.as_str();
        let instructions = &commands.instructions;
        let channel = if commands.prerelease_command {
            instructions.channel.as_ref()
        } else {
            instructions.channel.as_ref().or(channel)
        };
        if let Some(version) = &instructions.version {
            apply_release_as(&mut config, version.as_str())?;
        }
        let line = config.branch_line(branch)?;
        let build = BuildArgs {
            check_api: true,
            date: date.map(str::parse::<UtcDate>).transpose().map_err(|why| {
                Diagnostic::new("release.invalid_date", why, "Supply --date YYYY-MM-DD.")
            })?,
            prerelease: channel.cloned().map(BuildChannel::Candidate),
        };
        let files = destinations(&config)?;
        let (mut predictions, _) =
            crate::prediction::component_inputs(root, &config, line, &build)?;
        for (name, prediction) in &predictions {
            prediction
                .ignored_tag_warnings()
                .for_each(crate::lint::print_warning);
            require_published_changeset_release(
                root,
                target,
                &files[name],
                &config,
                name,
                prediction,
            )?;
        }
        if let Some(plan) = preview.as_deref_mut() {
            use crate::dry_run::State;
            let mut needs_checker = false;
            for (name, prediction) in &predictions {
                let component = config.components.get(name);
                if component.map_or(config.api_minimum, |c| c.api_minimum) {
                    crate::api_check::inputs(root, &prediction.state, &config, component)?;
                    needs_checker = true;
                    plan.add(
                        State::NotVerifiable,
                        format!("Release version for {name} depends on cargo-semver-checks"),
                    );
                }
            }
            if needs_checker {
                let dependent = if instructions.direct {
                    "File edits, target and pending branch updates, and publication depend on the checked release version"
                } else {
                    "File edits, managed branch and pull request depend on the checked release version"
                };
                plan.add(State::NotVerifiable, dependent);
                if let Some(command) = &config.release_commands.before_commit {
                    crate::release_commands::preview(
                        plan,
                        State::NotVerifiable,
                        "Before release commit (if a release is pending)",
                        command,
                    );
                }
                if instructions.direct
                    && !config.publish.is_empty()
                    && let Some(command) = &config.release_commands.before_publication
                {
                    crate::release_commands::preview(
                        plan,
                        State::NotVerifiable,
                        "Before package publication (if a package is released)",
                        command,
                    );
                }
                if instructions.direct
                    && let Some(command) = &config.release_commands.after_publication
                {
                    crate::release_commands::preview(
                        plan,
                        State::NotVerifiable,
                        "After publication (if all releases become public)",
                        command,
                    );
                }
                plan.add(State::NotVerifiable, "Forge write permissions");
                return Ok(None);
            }
        }
        crate::prediction::finish_predictions(root, &config, None, &build, &mut predictions)?;
        if let Some(notes) = &instructions.notes {
            for prediction in predictions.values_mut() {
                prediction.overrides.notes.push(notes.clone());
            }
        }
        let mut published = Vec::new();
        for (name, prediction) in &predictions {
            prediction.check_line(line)?;
            if let Some(release) = &prediction.state.last_release {
                match version_files::version_drift(
                    root,
                    target,
                    false,
                    &config,
                    config.components.get(name),
                    release,
                ) {
                    Ok(findings) => findings.iter().for_each(crate::lint::print_warning),
                    Err(warning) => crate::lint::print_warning(&warning),
                }
            }
            let path = &files[name];
            let Some(text) = prediction.version_text() else {
                continue;
            };
            if channel.is_none() {
                require_stable_request(snapshot.path(), target, path, &config, name, prediction)?;
                if let Some(head) = &snapshot.previous
                    && !commands.prerelease_command
                    && snapshot.instructions.channel.is_none()
                {
                    require_stable_request(
                        snapshot.path(),
                        head.as_str(),
                        path,
                        &config,
                        name,
                        prediction,
                    )?;
                }
            } else {
                if prediction
                    .state
                    .version_tags
                    .iter()
                    .any(|(tag, _)| tag == text)
                {
                    published.push(name.clone());
                    continue;
                }
                if latest_heading(root, target, path, &config, name)?
                    .as_ref()
                    .is_some_and(|(latest, _)| latest.as_str() == text)
                {
                    return Err(Diagnostic::new(
                        "release.unpublished_candidate",
                        format!("Candidate {text} has already merged."),
                        "Publish the merged candidate PR before preparing another candidate.",
                    ));
                }
            }
        }
        for name in published {
            predictions.remove(&name);
        }
        let mut blockers = Vec::new();
        for (name, prediction) in &mut predictions {
            prediction.version_targets =
                crate::version_targets::assess_prediction(root, &config, name, prediction)?;
            blockers.extend(
                prediction
                    .version_targets
                    .iter()
                    .filter_map(|target| target.blocker.clone()),
            );
        }
        if let Some(preview) = preview {
            for prediction in predictions.values() {
                preview.version_targets(&prediction.version_targets);
            }
            if !blockers.is_empty() {
                return Ok(None);
            }
        }
        if let Some(blocker) = blockers.into_iter().next() {
            return Err(blocker);
        }
        Ok(Some(Self {
            config,
            predictions,
        }))
    }
}

/// Name the component in a section that leaves its own changelog file.
pub(crate) fn pull_section(config: &Config, name: &str, section: &str) -> String {
    match section.strip_prefix("# ") {
        Some(rest) if config.changelog_aggregation.is_none() && name != "." => {
            format!("# {name} {rest}")
        }
        _ => section.to_owned(),
    }
}

/// The file edits of the release commit and the changelog for the PR body.
pub(super) fn edits(
    snapshot: &ReleaseSnapshot,
    plan: Plan,
    date: &str,
    owners: &[String],
    summaries: &super::summaries::Summaries,
    preview: Option<&mut crate::dry_run::Plan>,
) -> Result<(bumpthis_forge::ReleaseEdits, Vec<String>), Diagnostic> {
    let root = snapshot.path();
    let target = snapshot.target.as_str();
    let Plan {
        config,
        predictions,
    } = plan;
    let files = destinations(&config)?;
    let accepted = summaries.for_pending(
        &predictions
            .iter()
            .filter(|(_, prediction)| prediction.version.is_some())
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
    )?;
    let mut versions = BTreeMap::new();
    let mut notes = BTreeMap::<&str, Vec<String>>::new();
    let mut pull_notes = Vec::new();
    for (name, prediction) in predictions {
        let Some(text) = prediction.version_text() else {
            continue;
        };
        let version = ReleaseVersion::parse_for_scheme(text, prediction.release_scheme())
            .expect("stable or numbered candidate");
        let path = &files[&name];
        versions.insert(name.clone(), version.clone());
        let date =
            bumpthis_config::changelog::format_date(date, config.changelog_date_format(&name))?;
        let heading = if config.changelog_aggregation.is_some() && name != "." {
            format!("{name} {version} ({date})")
        } else {
            format!("{version} ({date})")
        };
        let mut section = crate::changelog::notes(&prediction, Some(&heading))?.markdown;
        if prediction.changelog.changelog_template.is_some() {
            if accepted.contains_key(&name) {
                return Err(crate::changelog::template_summary_error());
            }
        } else {
            summaries.apply(
                snapshot,
                path,
                accepted.get(&name).copied(),
                &name,
                &prediction,
                &mut section,
            )?;
        }
        if let Some(api) = &prediction.api_evidence {
            section.push_str(&format!("\n{api}\n"));
        }
        pull_notes.push(pull_section(&config, &name, &section));
        notes.entry(path).or_default().push(section);
    }
    let edits = release_edits(
        root,
        target,
        &config,
        &versions,
        notes,
        Some(owners),
        preview,
    )?;
    Ok((edits, pull_notes))
}

fn require_published_changeset_release(
    root: &Path,
    revision: &str,
    path: &str,
    config: &Config,
    name: &str,
    prediction: &Prediction,
) -> Result<(), Diagnostic> {
    let removals = &prediction.overrides.removed_change_files;
    if removals.is_empty() {
        return Ok(());
    }
    let Some((version, line)) = latest_heading(root, revision, path, config, name)? else {
        return Ok(());
    };
    let Some(stable) = prediction.release_scheme().parse_stable(version.as_str()) else {
        return Ok(());
    };
    if prediction.state.last_release.as_ref().is_some_and(|last| {
        !prediction
            .release_scheme()
            .compare(&stable, &last.version)
            .is_gt()
    }) {
        return Ok(());
    }
    // A squash can replace the managed commit message. The dated heading and
    // consumed change file still identify the same integration in its tree.
    if removals.contains(&bumpthis_git::line_origin(root, revision, path, line)?) {
        return Err(Diagnostic::new(
            "release.unpublished_stable",
            format!("The release commit for {name} {version} has already merged."),
            "Run release for the merged managed pull request to finish publication.",
        ));
    }
    Ok(())
}

pub(super) fn latest_heading(
    root: &Path,
    revision: &str,
    path: &str,
    config: &Config,
    name: &str,
) -> Result<Option<(ReleaseVersion, usize)>, Diagnostic> {
    let Some(RootFile::Regular(bytes)) = read_root_files(root, revision, &[path])?.remove(path)
    else {
        return Ok(None);
    };
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| invalid(format!("Invalid UTF-8 changelog at '{path}'.")))?;
    latest_section(root, revision, path, text, config, name)
}

pub(crate) fn latest_section_version(
    root: &Path,
    revision: &str,
    path: &str,
    text: &str,
    config: &Config,
    name: &str,
) -> Result<Option<ReleaseVersion>, Diagnostic> {
    Ok(latest_section(root, revision, path, text, config, name)?.map(|(version, _)| version))
}

fn latest_section(
    root: &Path,
    revision: &str,
    path: &str,
    text: &str,
    config: &Config,
    name: &str,
) -> Result<Option<(ReleaseVersion, usize)>, Diagnostic> {
    for (index, line) in text.lines().enumerate() {
        let Some((label, date)) = line
            .strip_prefix("# ")
            .and_then(|line| line.strip_suffix(')'))
            .and_then(|line| line.rsplit_once(" ("))
        else {
            continue;
        };
        let label = if config.changelog_aggregation.is_some() && name != "." {
            label
                .strip_prefix(name)
                .and_then(|label| label.strip_prefix(' '))
        } else {
            Some(label)
        };
        let scheme = config.release_scheme(config.components.get(name));
        let Some(version) = label.and_then(|text| ReleaseVersion::parse_for_scheme(text, scheme))
        else {
            continue;
        };
        if bumpthis_config::changelog::read_date(date, config.changelog_date_format(name)).is_none()
        {
            // The repository may have changed formats since it wrote this heading.
            let origin = bumpthis_git::line_origin(root, revision, path, index + 1)?;
            let historical = bumpthis_config::load_at_revision(root, &origin)?;
            if bumpthis_config::changelog::read_date(date, historical.changelog_date_format(name))
                .is_none()
            {
                continue;
            }
        }
        return Ok(Some((version, index + 1)));
    }
    Ok(None)
}

fn require_stable_request(
    root: &Path,
    revision: &str,
    path: &str,
    config: &Config,
    name: &str,
    prediction: &crate::prediction::Prediction,
) -> Result<(), Diagnostic> {
    let current = prediction.baseline.as_ref();
    let scheme = prediction.release_scheme();
    let pending = |base: &bumpthis_core::StableVersion| {
        current.is_none_or(|version| scheme.compare(version, base).is_lt())
    };
    let latest = latest_heading(root, revision, path, config, name)?;
    let candidate_base = |text: &str| {
        let version = scheme.prerelease_tag(text)?;
        ReleaseVersion::parse(version.as_ref())?.candidate_base()
    };
    if latest
        .and_then(|(v, _)| candidate_base(v.as_str()))
        .as_ref()
        .is_some_and(pending)
        || prediction
            .state
            .version_tags
            .iter()
            .filter_map(|(v, _)| candidate_base(v.as_str()))
            .any(|base| pending(&base))
    {
        return Err(Diagnostic::new(
            "release.promotion_required",
            format!("Component '{name}' has an active candidate."),
            "Choose --prerelease CHANNEL or --promote CANDIDATE_PR.",
        ));
    }
    Ok(())
}

pub(crate) fn release_edits(
    root: &Path,
    target: &str,
    config: &Config,
    component_versions: &BTreeMap<String, ReleaseVersion>,
    notes: BTreeMap<&str, Vec<String>>,
    owners: Option<&[String]>,
    preview: Option<&mut crate::dry_run::Plan>,
) -> Result<bumpthis_forge::ReleaseEdits, Diagnostic> {
    let VersionEdits {
        sources,
        mut edits,
        skipped,
    } = version_edits(
        root,
        target,
        config,
        component_versions,
        owners,
        &BTreeMap::new(),
    )?;
    if let Some(plan) = preview {
        plan.skipped_dependency_updates(skipped);
    }
    for (path, sections) in notes {
        if sources.contains_key(path) || edits.contains_key(path) {
            return Err(invalid(format!(
                "Changelog '{path}' conflicts with a release manifest or lockfile."
            )));
        }
        let mut text = sections.join("\n");
        match read_root_files(root, target, &[path])?.remove(path) {
            None => (),
            Some(RootFile::Regular(bytes)) => {
                let old = str::from_utf8(&bytes)
                    .map_err(|_| invalid(format!("Changelog '{path}' is not UTF-8.")))?;
                text = super::changelog::insert_sections(old, &text);
            }
            Some(RootFile::NonRegular) => {
                return Err(invalid(format!(
                    "Expected a regular changelog at '{path}'."
                )));
            }
        }
        edits.insert(path.into(), text);
    }
    let mut edits: bumpthis_forge::ReleaseEdits = edits
        .into_iter()
        .map(|(path, text)| (path, Some(text)))
        .collect();
    for file in bumpthis_config::changesets::read(root, target, config)?.files {
        let remaining: Vec<_> = file
            .components
            .keys()
            .filter(|name| {
                !component_versions
                    .get(*name)
                    .is_some_and(|v| v.candidate_channel().is_none())
            })
            .collect();
        if !remaining.is_empty() {
            if remaining.len() == file.components.len() {
                continue;
            }
            // A shared file can outlive a stable release of one recipient
            // when another recipient is still on a candidate.
            let mut pending = false;
            for name in remaining {
                let tags = bumpthis_git::tags_in_range(root, target, Some(&file.updated[name]))?;
                let component = config.components.get(name);
                let template = component.map_or(&config.tag_template, |c| &c.tag_template);
                let format = bumpthis_git::TagFormat::for_component(
                    component.map(|_| name.as_str()),
                    Some(template),
                )?;
                let scheme = crate::repository::version_scheme(config, component);
                if !tags
                    .iter()
                    .any(|tag| format.version_for_scheme(tag, scheme).is_some())
                {
                    pending = true;
                    break;
                }
            }
            if pending {
                continue;
            }
        }
        if edits.insert(file.path.clone(), None).is_some() {
            return Err(invalid(format!(
                "Change file '{}' conflicts with another release edit.",
                file.path
            )));
        }
    }
    config
        .dependency_update_exclusions
        .check_edits(edits.keys())?;
    Ok(edits)
}

type Files = BTreeMap<String, String>;

#[derive(Default)]
pub(crate) struct VersionEdits {
    pub sources: Files,
    pub edits: Files,
    pub skipped: Vec<version_files::SkippedDependencyUpdate>,
}

pub(crate) fn version_edits(
    root: &Path,
    target: &str,
    config: &Config,
    component_versions: &BTreeMap<String, ReleaseVersion>,
    owners: Option<&[String]>,
    published_npm: &BTreeMap<std::path::PathBuf, ReleaseVersion>,
) -> Result<VersionEdits, Diagnostic> {
    if component_versions.is_empty() {
        return Ok(VersionEdits::default());
    }
    let targets =
        crate::version_targets::assess_all(root, target, config, component_versions, true)?;
    bumpthis_config::version_targets::require_valid(&targets)?;
    let mut manifests = crate::version_targets::ManifestVersions::default();
    for (name, version) in component_versions {
        let details = targets
            .iter()
            .filter(|v| v.component == *name)
            .cloned()
            .collect::<Vec<_>>();
        for manifest in version_files::release_manifests(root, target, config, name)? {
            let platform =
                bumpthis_config::version_targets::manifest_target_at(root, target, &manifest)?;
            manifests.insert(manifest, platform, version, &details)?;
        }
    }
    let formats = manifests
        .versions
        .keys()
        .filter_map(|path| path.rsplit('/').next())
        .collect();
    let mut sources = manifest_sources(root, target, &formats)?;
    let exclusions = &config.dependency_update_exclusions;
    let skipped = exclusions.skipped(sources.keys());
    let mut edits = version_files::plan_target_versions(
        &sources,
        &manifests.versions,
        owners,
        published_npm,
        &manifests.python,
        exclusions,
    )?;
    version_files::plan_release_version_files(
        root,
        target,
        target,
        config,
        component_versions,
        &mut sources,
        &mut edits,
    )?;
    exclusions.check_edits(edits.keys())?;
    version_files::plan_lockfiles(root, target, &manifests.versions, &mut sources, &mut edits)?;
    Ok(VersionEdits {
        sources,
        edits,
        skipped,
    })
}
