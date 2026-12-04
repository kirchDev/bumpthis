use std::path::PathBuf;

use bumpthis_config::{Component, Config};
use bumpthis_core::{Bump, BumpReport, Diagnostic, Location};
use bumpthis_git::{ReleaseState, StableVersion, TagFormat, read_release_state};

#[derive(clap::Args)]
pub struct Args {
    /// Repository to inspect.
    #[arg(long, default_value = ".")]
    path: PathBuf,
    /// Name of the configured component to inspect.
    #[arg(long)]
    component: Option<String>,
}

fn select_component<'a>(
    config: &'a Config,
    requested: Option<&str>,
    command: &str,
) -> Result<Option<(&'a String, &'a Component)>, Diagnostic> {
    let components = &config.components;
    let hint =
        "Run `bumpthis components` to see the configured names, then select one with --component.";
    let selection = match requested {
        Some(name) => components.get_key_value(name).map(Some).ok_or_else(|| {
            Diagnostic::new(
                "cli.unknown_component",
                format!("Unknown component '{name}'."),
                hint,
            )
        }),
        None if components.len() > 1 => Err(Diagnostic::new(
            "cli.component_required",
            "Several components are configured.",
            hint,
        )),
        None => Ok(components.first_key_value()),
    };
    selection.map_err(|error| error.at(Location::Command(format!("bumpthis {command}"))))
}

pub fn predict(args: Args, command: &str) -> Result<Prediction, Diagnostic> {
    let preview = bumpthis_config::load_preview(&args.path)?;
    let component = select_component(&preview.config, args.component.as_deref(), command)?;
    let format = match component {
        Some((name, settings)) => {
            TagFormat::for_component(Some(name), Some(&settings.tag_template))
        }
        None => TagFormat::for_component(None, Some(&preview.config.tag_template)),
    }?;
    let mut state = read_release_state(&args.path, &format)?;
    if let Some((_, settings)) = component {
        state.retain_component_path(&args.path, &settings.path)?;
    }
    let current = StableVersion::parse(state.current_version()).expect("validated release version");
    let report = state.bump(current.stage(), &preview.config.rules);
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    let version = state.next_version(
        current.bumped(report.bump),
        Some(preview.config.initial_version),
    );
    Ok(Prediction {
        state,
        report,
        version,
    })
}

pub struct Prediction {
    pub state: ReleaseState,
    pub report: BumpReport<String>,
    version: Option<StableVersion>,
}

impl Prediction {
    pub fn print_summary(&self) {
        match &self.version {
            Some(version) => println!("{version} ({})", bump_name(self.report.bump)),
            None => println!("No release pending."),
        }
    }
}

pub fn bump_name(bump: Bump) -> &'static str {
    match bump {
        Bump::None => "none",
        Bump::Patch => "patch",
        Bump::Minor => "minor",
        Bump::Major => "major",
    }
}
