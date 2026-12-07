use bumpthis_core::Diagnostic;
use bumpthis_git::{StableVersion, head_commit, manifest_sources, stage_edits, worktree_root};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(clap::Args)]
pub struct Args {
    /// Repository to edit.
    #[arg(long, default_value = ".")]
    path: PathBuf,
    /// Cargo.toml owning workspace.package.version for inherited release targets.
    #[arg(long, value_name = "CARGO_TOML")]
    workspace_owner: Vec<String>,
    /// Stage the predicted stable release of a configured linked group.
    #[arg(long, value_name = "NAME", conflicts_with = "targets")]
    group: Option<String>,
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
    let (mut versions, markers) = match args.group {
        Some(group) => (
            group_targets(&root, &head, &group, &args.maintenance, args.date)?,
            BTreeMap::new(),
        ),
        None => (
            explicit_targets(args.targets)?,
            bumpthis_config::version_files::version_files_at_revision(&root, &head)?,
        ),
    };
    let marked = versions
        .extract_if(.., |path, _| markers.contains_key(path))
        .collect();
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
    bumpthis_config::version_files::plan_lockfiles(
        &root,
        &head,
        &versions,
        &mut sources,
        &mut edits,
    )?;
    stage_edits(&root, &head, &sources, &edits)?;
    let files: Vec<_> = edits.keys().collect();
    if json {
        crate::output::success("update-versions", serde_json::json!({"files":files}));
    } else {
        for file in files {
            println!("Staged {file}");
        }
    }
    Ok(())
}

fn group_targets(
    root: &Path,
    head: &str,
    group: &str,
    maintenance: &crate::repository::LineArgs,
    date: Option<bumpthis_core::UtcDate>,
) -> Result<BTreeMap<String, StableVersion>, Diagnostic> {
    let config = bumpthis_config::load_at_revision(root, head)?;
    let members = config.linked_groups.get(group).ok_or_else(|| {
        Diagnostic::new(
            "config.unknown_linked_group",
            format!("Unknown linked group '{group}' at the release commit."),
            "Choose a name from linked-groups in the committed configuration.",
        )
    })?;
    let line = maintenance.resolve(root, &config)?;
    let build = crate::prediction::BuildArgs {
        prerelease: None,
        date,
    };
    let (predictions, _) =
        crate::prediction::component_predictions(root, &config, line.as_ref(), None, &build)?;
    let mut versions = BTreeMap::new();
    for member in members {
        let prediction = &predictions[member];
        prediction.check_line(line.as_ref())?;
        if let Some(version) = &prediction.version {
            for path in bumpthis_config::version_files::component_manifests(
                root,
                head,
                &config.components[member],
            )? {
                versions.insert(path, version.clone());
            }
        }
    }
    Ok(versions)
}

fn explicit_targets(targets: Vec<String>) -> Result<BTreeMap<String, StableVersion>, Diagnostic> {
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
        let version = StableVersion::parse(requested).ok_or_else(invalid)?;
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
