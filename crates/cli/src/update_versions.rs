use bumpthis_config::{Updater, VersionFile};
use bumpthis_core::{Diagnostic, ReleaseVersion};
use bumpthis_git::{StableVersion, head_commit, manifest_sources, stage_edits, worktree_root};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(clap::Args)]
pub struct Args {
    /// Check the planned edit and list its files.
    #[arg(long)]
    dry_run: bool,
    /// Repository to edit.
    #[arg(long, default_value = ".")]
    path: PathBuf,
    /// Cargo.toml owning workspace.package.version for inherited release targets.
    #[arg(long, value_name = "CARGO_TOML")]
    workspace_owner: Vec<String>,
    /// Stage the predicted stable release of a configured linked group or version family.
    #[arg(long, value_name = "NAME", conflicts_with = "targets")]
    group: Option<String>,
    /// Update only the configured version fields owned by this component.
    #[arg(long, value_name = "NAME", conflicts_with = "group")]
    component: Option<String>,
    #[command(flatten)]
    maintenance: crate::repository::LineArgs,
    /// UTC date for a linked calendar release (YYYY-MM-DD).
    #[arg(long, requires = "group")]
    date: Option<bumpthis_core::UtcDate>,
    /// Repository-relative manifest or configured version file and its new stable version.
    #[arg(required_unless_present = "group", value_name = "FILE=VERSION")]
    targets: Vec<String>,
}

pub fn run(args: Args, json: bool) -> Result<(), Diagnostic> {
    let root = worktree_root(&args.path)?;
    let head = head_commit(&root)?.ok_or_else(|| {
        Diagnostic::new(
            "manifest.no_commit",
            "The repository has no release snapshot.",
            "Commit the manifests before updating their versions.",
        )
    })?;
    let config = bumpthis_config::load_at_revision(&root, &head)?;
    let mut group_plan = None;
    let (mut versions, markers) = match args.group {
        Some(group) => {
            let components = group_versions(&root, &config, &group, &args.maintenance, args.date)?;
            let mut versions = BTreeMap::new();
            for (name, version) in &components {
                for path in
                    bumpthis_config::version_files::release_manifests(&root, &head, &config, name)?
                {
                    versions.insert(path, version.clone());
                }
            }
            group_plan = Some(components);
            (versions, BTreeMap::new())
        }
        None => {
            let markers = bumpthis_config::version_files::version_files_for_component_at_revision(
                &root,
                &head,
                args.component.as_deref(),
            )?;
            (explicit_targets(args.targets, &markers)?, markers)
        }
    };
    let marked: BTreeMap<_, _> = versions
        .extract_if(.., |path, _| markers.contains_key(path))
        .collect();
    let mut details = if let Some(components) = &group_plan {
        let releases = components
            .iter()
            .map(|(name, version)| (name.clone(), version.clone().into()))
            .collect();
        crate::version_targets::assess_all(&root, &head, &config, &releases, true)?
    } else {
        let mut details = Vec::new();
        for (path, version) in &marked {
            let release = ReleaseVersion::from(version.clone());
            for file in &markers[path] {
                details.extend(bumpthis_config::version_targets::assess_file(
                    &root, &head, &config, file, &release,
                )?);
            }
        }
        details
    };
    bumpthis_config::version_targets::require_valid(&details)?;
    if args.component.is_some()
        && let Some(path) = versions.keys().next()
    {
        return Err(Diagnostic::new(
            "manifest.invalid_target",
            format!("No matching component version field for '{path}'."),
            "Choose a configured version file owned by the selected component.",
        ));
    }
    let formats = versions
        .keys()
        .filter_map(|path| path.rsplit('/').next())
        .collect();
    let mut sources = manifest_sources(&root, &head, &formats)?;
    let exclusions = &config.dependency_update_exclusions;
    let skipped = exclusions.skipped(sources.keys());
    let mut manifests = crate::version_targets::ManifestVersions::default();
    for (path, version) in &versions {
        let target = bumpthis_config::version_targets::manifest_target_at(&root, &head, path)?;
        let release = version.clone().into();
        let rows =
            bumpthis_config::version_targets::assess_manifest(&config, path, target, &release);
        bumpthis_config::version_targets::require_valid(&rows)?;
        if group_plan.is_none() {
            details.extend_from_slice(&rows);
        }
        manifests.insert(path.clone(), target, &release, &rows)?;
    }
    let mut edits = bumpthis_config::version_files::plan_target_versions(
        &sources,
        &manifests.versions,
        Some(&args.workspace_owner),
        &BTreeMap::new(),
        &manifests.python,
        exclusions,
    )?;
    bumpthis_config::version_files::plan_version_files(
        &root,
        &head,
        &marked,
        &markers,
        &mut sources,
        &mut edits,
    )?;
    if let Some(versions) = group_plan {
        bumpthis_config::version_files::plan_component_version_files(
            &root,
            &head,
            &config,
            &versions,
            &mut sources,
            &mut edits,
        )?;
    }
    exclusions.check_edits(edits.keys())?;
    bumpthis_config::version_files::plan_lockfiles(
        &root,
        &head,
        &manifests.versions,
        &mut sources,
        &mut edits,
    )?;
    if args.dry_run {
        bumpthis_git::check_edits(&root, &head, &sources, &edits)?;
    } else {
        stage_edits(&root, &head, &sources, &edits)?;
    }
    let files: Vec<_> = edits.keys().collect();
    if json {
        let mut data = serde_json::json!({"files": files});
        if !details.is_empty() {
            data["versionTargets"] = serde_json::json!(details);
        }
        if !skipped.is_empty() {
            data["skippedDependencyUpdates"] = serde_json::json!(skipped);
        }
        crate::output::success("update-versions", data);
    } else {
        for target in &details {
            println!("{}", target.summary());
        }
        for entry in &skipped {
            println!("{}", entry.summary());
        }
        let action = if args.dry_run {
            "Would stage"
        } else {
            "Staged"
        };
        for file in files {
            println!("{action} {file}");
        }
    }
    Ok(())
}

fn group_versions(
    root: &Path,
    config: &bumpthis_config::Config,
    group: &str,
    maintenance: &crate::repository::LineArgs,
    date: Option<bumpthis_core::UtcDate>,
) -> Result<BTreeMap<String, StableVersion>, Diagnostic> {
    let group_members = config
        .linked_groups
        .get(group)
        .or_else(|| config.version_families.get(group));
    let members = group_members.ok_or_else(|| {
        Diagnostic::new(
            "config.unknown_linked_group",
            format!("Unknown linked group '{group}' at the release commit."),
            "Choose a name from linked-groups or version-families in the committed configuration.",
        )
    })?;
    let line = maintenance.resolve(root, config)?;
    let build = crate::prediction::BuildArgs {
        check_api: false,
        prerelease: None,
        date,
    };
    let (predictions, _) =
        crate::prediction::component_predictions(root, config, line.as_ref(), None, &build)?;
    let mut versions = BTreeMap::new();
    for member in members {
        let prediction = &predictions[member];
        prediction.check_line(line.as_ref())?;
        if let Some(version) = &prediction.version {
            versions.insert(member.clone(), version.clone());
        }
    }
    Ok(versions)
}

fn explicit_targets(
    targets: Vec<String>,
    markers: &BTreeMap<String, Vec<VersionFile>>,
) -> Result<BTreeMap<String, StableVersion>, Diagnostic> {
    let mut versions = BTreeMap::new();
    for input in targets {
        let invalid = || {
            Diagnostic::new(
                "manifest.invalid_target",
                format!("Invalid release target {input}."),
                "Specify a repository-relative file path and a stable version as FILE=VERSION.",
            )
        };
        let (path, requested) = input.rsplit_once('=').ok_or_else(invalid)?;
        let parse = if markers.get(path).is_some_and(|files| {
            files
                .iter()
                .all(|file| file.updater == Updater::Marker && file.key.is_some())
        }) {
            StableVersion::parse_release
        } else {
            StableVersion::parse
        };
        let version = parse(requested).ok_or_else(invalid)?;
        if versions.insert(path.to_owned(), version).is_some() {
            return Err(Diagnostic::new(
                "manifest.duplicate_target",
                format!("Multiple versions requested for {path}."),
                "Specify each release target once.",
            ));
        }
    }
    Ok(versions)
}
