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
    Woodpecker,
}

impl Provider {
    fn write_record(self, record: &str) -> Result<(), Diagnostic> {
        let path = match self {
            Self::Woodpecker => return Ok(()),
            Self::Gitlab => PathBuf::from(".bumpthis-gitlab.env"),
            provider => {
                let key = match provider {
                    Self::Github => "GITHUB_OUTPUT",
                    Self::Forgejo => "FORGEJO_OUTPUT",
                    Self::Gitea => "GITEA_OUTPUT",
                    Self::Bitbucket => "BITBUCKET_PIPELINES_VARIABLES_PATH",
                    Self::Gitlab | Self::Woodpecker => unreachable!(),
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

    pub fn write(self, prediction: &Prediction) -> Result<(), Diagnostic> {
        let version = prediction.version_text().unwrap_or("");
        let pending = prediction.version.is_some();
        let bump = prediction.bump;
        let record = match self {
            Self::Gitlab | Self::Bitbucket => format!(
                "BUMPTHIS_PENDING={pending}\nBUMPTHIS_NEXT_VERSION={version}\nBUMPTHIS_BUMP={bump}\n"
            ),
            _ => format!("pending={pending}\nnext-version={version}\nbump={bump}\n"),
        };
        self.write_record(&record)
    }

    pub fn release_result(self, document: &serde_json::Value) -> Result<(), Diagnostic> {
        if matches!(self, Self::Github | Self::Forgejo | Self::Gitea) {
            self.write_record(&format!("result={document}\n"))?;
        }
        Ok(())
    }
}

pub fn invalid_command() -> Diagnostic {
    Diagnostic::new(
        "ci.invalid_command",
        "Expected a quoted CLI command.",
        "Provide a bumpthis subcommand and its arguments.",
    )
}

pub fn arguments(provider: Provider, command: &str) -> Result<Vec<std::ffi::OsString>, Diagnostic> {
    use clap::ValueEnum;
    let mut words = shell_words::split(command).map_err(|_| invalid_command())?;
    if words.is_empty() {
        return Err(invalid_command());
    }
    let next = words
        .iter()
        .find(|word| word.as_str() != "--json")
        .is_some_and(|word| word == "next");
    if next
        && !matches!(provider, Provider::Woodpecker)
        && !words.iter().any(|w| matches!(w.as_str(), "-h" | "--help"))
    {
        if !words.iter().any(|w| w == "--json") {
            words.insert(0, "--json".into());
        }
        words.extend([
            "--ci-output".into(),
            provider.to_possible_value().unwrap().get_name().into(),
        ]);
    }
    Ok(std::iter::once("bumpthis".into())
        .chain(words.into_iter().map(Into::into))
        .collect())
}
