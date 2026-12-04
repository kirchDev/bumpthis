use std::path::{Path, PathBuf};

use bumpthis_config::{Component, Config};
use bumpthis_core::{Diagnostic, Location};
use bumpthis_git::{ComponentHistory, ReleaseState, TagFormat, read_release_state};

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
        self.selected_history(config, &format, component)
    }

    pub fn selected_history(
        &self,
        config: &Config,
        format: &TagFormat,
        component: Option<&Component>,
    ) -> Result<ReleaseState, Diagnostic> {
        match component {
            Some(settings) => component_history(&self.path, config)?.read(format, &settings.path),
            None => read_release_state(&self.path, format),
        }
    }
}

pub fn component_history<'a>(
    path: &'a Path,
    config: &Config,
) -> Result<ComponentHistory<'a>, Diagnostic> {
    ComponentHistory::new(
        path,
        config
            .components
            .values()
            .map(|settings| settings.path.as_path()),
    )
}
