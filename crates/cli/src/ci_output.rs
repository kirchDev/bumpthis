use crate::prediction::Prediction;
use bumpthis_core::Diagnostic;
use std::{fs::OpenOptions, io::Write, path::PathBuf};

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Provider {
    Github,
    Forgejo,
    Gitea,
    Gitlab,
    Bitbucket,
}

impl Provider {
    pub fn write(self, prediction: &Prediction) -> Result<(), Diagnostic> {
        let path = match self {
            Self::Gitlab => PathBuf::from(".bumpthis-gitlab.env"),
            provider => {
                let key = match provider {
                    Self::Github => "GITHUB_OUTPUT",
                    Self::Forgejo => "FORGEJO_OUTPUT",
                    Self::Gitea => "GITEA_OUTPUT",
                    Self::Bitbucket => "BITBUCKET_PIPELINES_VARIABLES_PATH",
                    Self::Gitlab => unreachable!(),
                };
                std::env::var_os(key)
                    .filter(|p| !p.is_empty())
                    .map(PathBuf::from)
                    .ok_or_else(|| {
                        Diagnostic::new(
                            "ci.output_missing",
                            format!("Missing {key}."),
                            "Run inside the selected CI runner.",
                        )
                    })?
            }
        };
        let version = prediction.version_text().unwrap_or("");
        let pending = prediction.version.is_some();
        let bump = prediction.bump;
        let record = match self {
            Self::Gitlab | Self::Bitbucket => format!(
                "BUMPTHIS_PENDING={pending}\nBUMPTHIS_NEXT_VERSION={version}\nBUMPTHIS_BUMP={bump}\n"
            ),
            _ => format!("pending={pending}\nnext-version={version}\nbump={bump}\n"),
        };
        let replace = matches!(self, Self::Gitlab);
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(replace)
            .append(!replace)
            .open(&path)
            .and_then(|mut file| file.write_all(record.as_bytes()))
            .map_err(|error| {
                Diagnostic::new(
                    "ci.output_write",
                    format!("{}: {error}", path.display()),
                    "Check the CI output file permissions.",
                )
            })
    }
}
