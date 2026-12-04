use std::path::PathBuf;

use bumpthis_config::{Component, Config};
use bumpthis_core::{Diagnostic, Location};
use bumpthis_git::{ReleaseState, TagFormat, read_release_state};

#[derive(clap::Args)]
pub struct RepositoryArgs {
    /// Repository to inspect.
    #[arg(long, default_value = ".")]
    pub path: PathBuf,
    /// Name of the configured component to inspect.
    #[arg(long)]
    pub component: Option<String>,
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

impl RepositoryArgs {
    pub fn select<'a>(
        &self,
        config: &'a Config,
        command: &str,
    ) -> Result<(TagFormat, Option<&'a Component>), Diagnostic> {
        let component = select_component(config, self.component.as_deref(), command)?;
        match component {
            Some((name, settings)) => Ok((
                TagFormat::for_component(Some(name), Some(&settings.tag_template))?,
                Some(settings),
            )),
            None => Ok((
                TagFormat::for_component(None, Some(&config.tag_template))?,
                None,
            )),
        }
    }

    pub fn history(&self, config: &Config, command: &str) -> Result<ReleaseState, Diagnostic> {
        let (format, component) = self.select(config, command)?;
        self.selected_history(&format, component)
    }

    pub fn selected_history(
        &self,
        format: &TagFormat,
        component: Option<&Component>,
    ) -> Result<ReleaseState, Diagnostic> {
        let mut state = read_release_state(&self.path, format)?;
        if let Some(settings) = component {
            state.retain_component_path(&self.path, &settings.path)?;
        }
        Ok(state)
    }
}
