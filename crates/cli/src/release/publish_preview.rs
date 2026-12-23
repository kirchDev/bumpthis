use super::registry;
use crate::{
    prediction::{BuildArgs, component_predictions},
    release_pr::{
        forge_error,
        plan::{VersionEdits, version_edits},
    },
};
use bumpthis_config::version_files;
use bumpthis_core::{BuildChannel, Diagnostic, ReleaseVersion, UtcDate};
use bumpthis_forge::{PreviewCheckout, Tag};
use bumpthis_git::TagFormat;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Copy, clap::ValueEnum)]
enum Channel {
    Snapshot,
    Nightly,
}

#[derive(clap::Args)]
pub struct Args {
    channel: Channel,
    #[command(flatten)]
    maintenance: crate::repository::LineArgs,
    /// Source checkout with full history and tags.
    #[arg(long, default_value = ".")]
    path: PathBuf,
    /// UTC date for the build. Defaults to the source commit's UTC date.
    #[arg(long)]
    date: Option<UtcDate>,
}

fn invalid(message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(
        "release.preview",
        message,
        "Check the preview configuration and source checkout.",
    )
}

pub fn run(args: Args, json: bool) -> Result<(), Diagnostic> {
    let source = bumpthis_git::worktree_root(&args.path)?;
    let root = source.as_path();
    let head = &bumpthis_git::head_commit(root)?
        .ok_or_else(|| invalid("The repository has no source commit."))?;
    let config = bumpthis_config::load_at_revision(root, head)?;
    let build = BuildArgs {
        check_api: false,
        prerelease: Some(match args.channel {
            Channel::Snapshot => BuildChannel::Snapshot,
            Channel::Nightly => BuildChannel::Nightly,
        }),
        date: args.date,
    };
    let line = args.maintenance.resolve(&source, &config)?;
    let (predictions, _) = component_predictions(root, &config, line.as_ref(), None, &build)?;
    let mut published_npm = BTreeMap::new();
    let mut versions = BTreeMap::new();
    let mut pending = BTreeMap::new();
    let mut tags = Vec::new();
    for (name, prediction) in &predictions {
        prediction.check_line(line.as_ref())?;
        let Some(text) = prediction.version_text() else {
            if let (Some(component), Some(release)) =
                (config.components.get(name), &prediction.state.last_release)
            {
                let dir = component.path.strip_prefix(".").unwrap_or(&component.path);
                published_npm.insert(dir.join("package.json"), release.version.clone().into());
            }
            continue;
        };
        let version = ReleaseVersion::parse_preview_with(text, prediction.release_scheme())
            .ok_or_else(|| invalid("Invalid preview version."))?;
        if matches!(args.channel, Channel::Nightly) {
            let component = config.components.get(name);
            let template = component.map_or(&config.tag_template, |c| &c.tag_template);
            let format =
                TagFormat::for_component(component.map(|_| name.as_str()), Some(template))?;
            tags.push(Tag::new(&format.tag(text)).map_err(forge_error)?);
        }
        if let Some(target) = config.publish.get(name) {
            let manifests = version_files::release_manifests(root, head, &config, name)?;
            let manifest = registry::manifest(name, target, &manifests)?;
            pending.insert(name.clone(), (manifest, version.clone(), target.clone()));
        }
        versions.insert(name.clone(), version);
    }
    let targets = crate::version_targets::assess_all(root, head, &config, &versions, true)?;
    bumpthis_config::version_targets::require_valid(&targets)?;
    let checkout = PreviewCheckout::new(&source).map_err(forge_error)?;
    if checkout.source.as_str() != head {
        return Err(invalid(
            "The source changed while planning the preview. Rerun the command.",
        ));
    }
    let root = checkout.path();
    let VersionEdits {
        sources,
        edits,
        skipped,
    } = version_edits(root, head, &config, &versions, None, &published_npm)?;
    let versions: crate::release_commands::Versions = versions
        .iter()
        .map(|(name, version)| (name.clone(), version.to_string()))
        .collect();
    let packages = registry::plan(
        root,
        head,
        head,
        &config,
        pending,
        &sources,
        versions.clone(),
    )?;
    if !packages.is_empty() {
        checkout.prepare(&edits).map_err(forge_error)?;
    }
    checkout.reserve(&source, &tags).map_err(forge_error)?;
    packages.publish_checkout(root, true)?;
    if json {
        let mut data = serde_json::json!({"versions": versions});
        if !targets.is_empty() {
            data["versionTargets"] = serde_json::json!(targets);
        }
        if !skipped.is_empty() {
            data["skippedDependencyUpdates"] = serde_json::json!(skipped);
        }
        crate::output::success("publish-preview", data);
    } else if versions.is_empty() {
        println!("No release pending.");
    } else {
        for target in &targets {
            println!("{}", target.summary());
        }
        for entry in &skipped {
            println!("{}", entry.summary());
        }
        for (name, version) in versions {
            println!("{name} {version}");
        }
    }
    Ok(())
}
