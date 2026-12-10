use std::path::{Path, PathBuf};

use bumpthis_config::{Component, Config};
use bumpthis_core::{Diagnostic, Location, VersionScheme};
use bumpthis_git::{
    ComponentHistory, ReleaseState, TagFormat, VersionLine, read_release_state_for_scheme,
};

#[derive(clap::Args)]
pub struct RepositoryArgs {
    /// Foreign configuration filename to import when several sources exist.
    #[arg(long, value_name = "FILENAME")]
    pub config_source: Option<String>,
    /// Repository to inspect.
    #[arg(long, default_value = ".")]
    pub path: PathBuf,
    /// Name of the configured component to inspect.
    #[arg(long)]
    pub component: Option<String>,
    #[command(flatten)]
    pub maintenance: LineArgs,
}

impl From<bumpthis_mcp::RepositoryRequest> for RepositoryArgs {
    fn from(request: bumpthis_mcp::RepositoryRequest) -> Self {
        Self {
            config_source: None,
            path: request.path,
            component: request.component,
            maintenance: LineArgs {
                branch: request.branch,
                line: request.line,
            },
        }
    }
}

#[derive(clap::Args, Default)]
pub struct LineArgs {
    /// Branch name to use for line selection when HEAD is detached.
    #[arg(long, conflicts_with = "line")]
    pub branch: Option<String>,
    /// Explicit maintenance range, e.g. "[1.0.0, 2.0.0)".
    #[arg(long)]
    pub line: Option<String>,
}

impl LineArgs {
    pub fn resolve(&self, path: &Path, config: &Config) -> Result<Option<VersionLine>, Diagnostic> {
        if config.maintenance_branches.is_empty() && self.line.is_none() && self.branch.is_none() {
            return Ok(None);
        }
        let explicit = match &self.line {
            Some(text) => Some(VersionLine::parse(text).ok_or_else(|| {
                Diagnostic::new(
                    "cli.invalid_line",
                    format!("Invalid maintenance range '{text}'."),
                    "Pass an increasing stable version range such as --line '[1.0.0, 2.0.0)'.",
                )
            })?),
            None => None,
        };
        let current = bumpthis_git::current_branch(path)?;
        if let (Some(actual), Some(requested)) = (&current, &self.branch)
            && actual != requested
        {
            return Err(Diagnostic::new(
                "cli.branch_mismatch",
                format!("HEAD is on '{actual}', but --branch names '{requested}'."),
                "Use the checked-out branch or supply --branch with a detached HEAD.",
            ));
        }
        let Some(branch) = current.as_ref().or(self.branch.as_ref()) else {
            return explicit.map(Some).ok_or_else(|| {
                Diagnostic::new(
                    "release.detached_head",
                    "HEAD is detached and maintenance branches are configured.",
                    "Pass --branch with the source branch name or --line with an explicit range.",
                )
            });
        };
        let configured = config.branch_line(branch)?;
        if let (Some(configured), Some(explicit)) = (configured, &explicit)
            && configured != explicit
        {
            return Err(Diagnostic::new(
                "config.conflicting_lines",
                format!("Branch '{branch}' selects {configured}, but --line selects {explicit}."),
                "Use the range configured for the checked-out branch.",
            ));
        }
        Ok(explicit.or_else(|| configured.cloned()))
    }
}

pub fn report_import(config: &Config, component: Option<&str>) -> Result<(), Diagnostic> {
    if let Some(notice) = config.import_notice(component)? {
        eprintln!("{notice}");
    }
    Ok(())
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

    pub fn selected_history(
        &self,
        config: &Config,
        format: &TagFormat,
        component: Option<&Component>,
        line: Option<&VersionLine>,
    ) -> Result<ReleaseState, Diagnostic> {
        let scheme = version_scheme(config, component);
        match component {
            Some(settings) => component_history(&self.path, config)?.read_with_scheme(
                format,
                Some(&settings.path),
                line,
                None,
                scheme,
            ),
            None => read_release_state_for_scheme(&self.path, format, line, scheme),
        }
    }
}

pub(crate) fn version_scheme(config: &Config, component: Option<&Component>) -> VersionScheme {
    component.map_or(config.version_scheme, |c| c.version_scheme)
}

pub fn component_history<'a>(
    path: &'a Path,
    config: &Config,
) -> Result<ComponentHistory<'a>, Diagnostic> {
    Ok(ComponentHistory::new(
        path,
        config
            .components
            .values()
            .map(|settings| settings.path.as_path()),
    )?
    .with_empty_commits(config.include_empty_commits))
}
