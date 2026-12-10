use bumpthis_config::{Updater, VersionFile};
use bumpthis_core::Diagnostic;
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
    let mut group_plan = None;
    let (mut versions, markers) = match args.group {
        Some(group) => {
            let config = bumpthis_config::load_at_revision(&root, &head)?;
            let components = group_versions(&root, &config, &group, &args.maintenance, args.date)?;
            let mut versions = BTreeMap::new();
            for (name, version) in &components {
                for path in
                    bumpthis_config::version_files::release_manifests(&root, &head, &config, name)?
                {
                    versions.insert(path, version.clone());
                }
            }
            group_plan = Some((config, components));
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
    let marked = versions
        .extract_if(.., |path, _| markers.contains_key(path))
        .collect();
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
    let mut edits =
        bumpthis_config::version_files::plan(&sources, &versions, &args.workspace_owner)?;
    bumpthis_config::version_files::plan_version_files(
        &root,
        &head,
        &marked,
        &markers,
        &mut sources,
        &mut edits,
    )?;
    if let Some((config, versions)) = group_plan {
        bumpthis_config::version_files::plan_component_version_files(
            &root,
            &head,
            &config,
            &versions,
            &mut sources,
            &mut edits,
        )?;
    }
    bumpthis_config::version_files::plan_lockfiles(
        &root,
        &head,
        &versions,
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
        crate::output::success("update-versions", serde_json::json!({"files":files}));
    } else {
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
