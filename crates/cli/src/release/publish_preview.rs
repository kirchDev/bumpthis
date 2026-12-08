use super::registry;
use crate::{
    prediction::{BuildArgs, component_predictions},
    release_pr::{forge_error, plan::release_edits},
};
use bumpthis_config::{Registry, version_files};
use bumpthis_core::{BuildChannel, Diagnostic, ReleaseVersion, UtcDate};
use bumpthis_forge::{PreviewCheckout, Tag};
use bumpthis_git::TagFormat;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, clap::ValueEnum)]
enum Channel {
    Snapshot,
    Nightly,
}

#[derive(clap::Args)]
pub struct Args {
    channel: Channel,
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
    let checkout = PreviewCheckout::new(&source).map_err(forge_error)?;
    let root = checkout.path();
    let head = checkout.source.as_str();
    let config = bumpthis_config::load_at_revision(root, head)?;
    let build = BuildArgs {
        prerelease: Some(match args.channel {
            Channel::Snapshot => BuildChannel::Snapshot,
            Channel::Nightly => BuildChannel::Nightly,
        }),
        date: args.date,
    };
    let (predictions, _) = component_predictions(root, &config, None, None, &build)?;
    let mut versions = BTreeMap::new();
    let mut pending = BTreeMap::new();
    let mut tags = Vec::new();
    for (name, prediction) in &predictions {
        let Some(text) = prediction.version_text() else {
            continue;
        };
        let version = ReleaseVersion::parse_preview(text)
            .ok_or_else(|| invalid("Invalid preview version."))?;
        if matches!(args.channel, Channel::Nightly) {
            let component = config.components.get(name);
            let template = component.map_or(&config.tag_template, |c| &c.tag_template);
            let format =
                TagFormat::for_component(component.map(|_| name.as_str()), Some(template))?;
            tags.push(Tag::new(&format.tag(text)).map_err(forge_error)?);
        }
        if let Some(&registry) = config.publish.get(name) {
            let filename = match registry {
                Registry::CratesIo => "Cargo.toml",
                Registry::Npm => "package.json",
            };
            let manifest = version_files::release_manifests(root, head, &config, name)?
                .into_iter()
                .find(|file| Path::new(file).ends_with(filename))
                .ok_or_else(|| {
                    invalid(format!(
                        "Published component '{name}' requires a {filename} package."
                    ))
                })?;
            pending.insert(name.clone(), (manifest, version.clone(), registry));
        }
        versions.insert(name.clone(), version);
    }
    let edits = release_edits(root, head, &config, &versions, BTreeMap::new(), None)?;
    let packages = registry::plan(root, head, &config, pending, &edits)?;
    if !packages.is_empty() {
        checkout.prepare(&edits).map_err(forge_error)?;
    }
    checkout.reserve(&source, &tags).map_err(forge_error)?;
    registry::publish_checkout(root, &packages)?;
    let versions: BTreeMap<_, _> = versions
        .iter()
        .map(|(name, version)| (name, version.as_str()))
        .collect();
    if json {
        crate::output::success("publish-preview", serde_json::json!({"versions": versions}));
    } else if versions.is_empty() {
        println!("No release pending.");
    } else {
        for (name, version) in versions {
            println!("{name} {version}");
        }
    }
    Ok(())
}
