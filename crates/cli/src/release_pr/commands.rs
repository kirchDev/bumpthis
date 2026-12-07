use bumpthis_config::Config;
use bumpthis_core::{Diagnostic, StableVersion};
use bumpthis_forge::{Discussion, Instructions};
use std::collections::BTreeMap;

use super::forge_error;

#[derive(Default)]
pub(super) struct Commands {
    pub instructions: Instructions,
    pub replies: Vec<String>,
    pub prerelease_command: bool,
}

impl Commands {
    pub fn read(
        discussion: &Discussion<'_>,
        config: &Config,
        mut highest_version: impl FnMut() -> Result<Option<StableVersion>, Diagnostic>,
    ) -> Result<Self, Diagnostic> {
        let comments = discussion.comments().map_err(forge_error)?;
        let mut result = Self::default();
        let mut permissions = BTreeMap::new();
        let mut minimum = None;
        let mut runner = None;
        for comment in &comments {
            let Some((prefix, rest)) = comment.body.trim().split_once(char::is_whitespace) else {
                continue;
            };
            if prefix != config.comment_mention {
                continue;
            }
            let (kind, value) = rest
                .trim()
                .split_once(char::is_whitespace)
                .unwrap_or((rest.trim(), ""));
            let value = value.trim();
            let permission = permissions
                .entry(&comment.author)
                .or_insert_with(|| discussion.can_write(&comment.author));
            let detail;
            let outcome = match permission {
                Err(error) => {
                    detail = format!(
                        "Ignored command because repository write access could not be verified ({error})."
                    );
                    &detail
                }
                Ok(false) => "Ignored command because repository write access is required.",
                Ok(true) => match kind {
                    "prerelease" if value == "off" => {
                        result.instructions.channel = None;
                        result.prerelease_command = true;
                        "Applied command to turn off pre-release."
                    }
                    "prerelease" => match value.parse() {
                        Ok(channel) => {
                            result.instructions.channel = Some(channel);
                            result.prerelease_command = true;
                            "Applied pre-release command."
                        }
                        Err(_) => {
                            "Ignored prerelease command because it requires a channel or off."
                        }
                    },
                    "release-as" => match StableVersion::parse(value) {
                        Some(version) => {
                            let highest = minimum
                                .get_or_insert_with(&mut highest_version)
                                .as_ref()
                                .map_err(Clone::clone)?;
                            if let Some(higher) = highest
                                && higher.precedence(&version).is_gt()
                            {
                                detail = format!(
                                    "Ignored release-as {version} because the current release already requires {higher}."
                                );
                                &detail
                            } else {
                                result.instructions.version = Some(version);
                                "Applied release-as command."
                            }
                        }
                        None => "Ignored release-as command because it requires a stable version.",
                    },
                    "notes" | "release-notes"
                        if !value.is_empty()
                            && !value.contains('\0')
                            && !value.lines().any(|line| line.trim() == "END_RELEASE_NOTES") =>
                    {
                        result.instructions.notes = Some(value.replace("\r\n", "\n"));
                        "Applied release notes command."
                    }
                    "notes" | "release-notes" => "Ignored invalid release notes.",
                    _ => "Ignored unknown release command.",
                },
            };
            let reply = format!("{outcome} (comment #{})", comment.id);
            // If identity cannot be verified, post the acknowledgement.
            let acknowledged = comments.iter().any(|c| {
                c.id > comment.id
                    && c.body == reply
                    && runner
                        .get_or_insert_with(|| discussion.runner().ok())
                        .as_ref()
                        == Some(&c.author)
            });
            if !acknowledged {
                result.replies.push(reply);
            }
        }
        if result.prerelease_command {
            return Ok(result);
        }
        let labels = discussion.labels().map_err(forge_error)?;
        for (channel, label) in &config.prerelease_labels {
            if labels.contains(label) {
                if result.instructions.channel.is_some() {
                    return Err(Diagnostic::new(
                        "release.conflicting_labels",
                        "Multiple pre-release labels on the release PR.",
                        "Keep one pre-release label.",
                    ));
                }
                result.instructions.channel = Some(channel.parse().map_err(|why| {
                    Diagnostic::new(
                        "release.invalid_channel",
                        why,
                        "Choose a valid pre-release channel.",
                    )
                })?);
            }
        }
        Ok(result)
    }
}
