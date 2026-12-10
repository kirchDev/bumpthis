//! One prediction per WASI instance. The browser supplies memory-backed stdio.
use bumpthis_core::{
    BuildChannel, BumpRules, HistoryEffect, Prerelease, ReleaseVersion, RevertTarget,
    StableVersion, UtcDate, VersionScheme, VersionStage, bump_history,
    changelog::render_grouped_changelog,
    parse,
    pull_request::{pull_request_trailer, squash_suffix},
    revert_markers::{is_object_id, revert_markers},
    snapshot,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, io};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    base_tag: String,
    breaking_as_minor: bool,
    feature_as_patch: bool,
    commits: Vec<Entry>,
    #[serde(default)]
    version_scheme: VersionScheme,
    #[serde(default)]
    prerelease: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    target_id: String,
    #[serde(default)]
    version_tags: String,
    candidate_changed: Option<bool>,
}

#[derive(Deserialize)]
struct Entry {
    id: Option<String>,
    message: String,
}

/// A singleton squash uses its title. Multiple messages attributed to a PR
/// let the shared renderer choose its highest surviving contribution.
fn pull_requests(commits: &[Entry]) -> Vec<Option<(u64, Option<&str>)>> {
    let mut titles = BTreeMap::new();
    let mut membership = Vec::with_capacity(commits.len());
    for entry in commits {
        let subject = entry.message.lines().next().unwrap_or_default();
        let marker = squash_suffix(subject)
            .map(|(title, number)| (number, Some(title)))
            .or_else(|| pull_request_trailer(&entry.message).map(|number| (number, None)));
        membership.push(marker.map(|(number, title)| {
            titles
                .entry(number)
                .and_modify(|t| *t = None)
                .or_insert(title);
            number
        }));
    }
    membership
        .into_iter()
        .map(|number| number.map(|n| (n, titles[&n])))
        .collect()
}

fn predict(input: Input) -> Result<Value, String> {
    if input.commits.len() > 500 {
        return Err("A playground input can contain at most 500 commits. Use a narrower range (<tag>..HEAD).".into());
    }
    let tag = input.base_tag.trim();
    let scheme = input.version_scheme.implementation();
    let baseline = if tag.is_empty() {
        None
    } else {
        Some(
            scheme.parse_stable(tag.strip_prefix('v').unwrap_or(tag)).ok_or(
                "Enter a stable base tag such as v1.2.3, or leave it empty for a first release.",
            )?,
        )
    };
    let mut rules = BumpRules::default();
    rules.breaking_as_minor_before_one = input.breaking_as_minor;
    rules.feature_as_patch_before_one = input.feature_as_patch;
    let mut ids = BTreeMap::new();
    for (i, entry) in input.commits.iter().enumerate() {
        if let Some(id) = entry.id.as_deref().filter(|id| !id.is_empty()) {
            if !is_object_id(id) {
                return Err(format!(
                    "Commit {} needs an ID of 4–64 hexadecimal digits.",
                    i + 1
                ));
            }
            if ids.insert(id.to_ascii_lowercase(), i).is_some() {
                return Err(format!("Commit {} repeats ID {id}.", i + 1));
            }
        }
    }
    let history = input.commits.iter().enumerate().map(|(i, entry)| {
        let effect = revert_markers(&entry.message).map_or(HistoryEffect::Ordinary, |markers| {
            let target = markers.prefix().and_then(|prefix| {
                let mut candidates = ids
                    .range(prefix.to_owned()..)
                    .take_while(|(id, _)| id.starts_with(prefix));
                let (id, &index) = candidates.next()?;
                (index < i && candidates.next().is_none() && markers.matches(id)).then_some(index)
            });
            HistoryEffect::Revert(target.map_or(RevertTarget::Unresolved, RevertTarget::InRange))
        });
        (i, parse(&entry.message), effect)
    });
    let stage = baseline
        .as_ref()
        .map_or(VersionStage::BelowOne, |version| scheme.stage(version));
    let report = bump_history(history, stage, &rules);
    // Calendar arithmetic also needs the date and tag history parsed below.
    let initial = scheme.default_initial();
    let version = if scheme.needs_date() {
        StableVersion::next_release(baseline.as_ref(), &initial, report.bump)
    } else {
        scheme
            .next_release(report.bump, baseline.as_ref(), &initial, Default::default())
            .expect("a scheme without a required date needs no date")
    };
    let version = version
        .map(|base| selected_version(&input, baseline.as_ref(), base))
        .transpose()?;
    let next = version.as_deref();
    let pulls = pull_requests(&input.commits);
    let notes = render_grouped_changelog(next, &report, |i| pulls[*i]);
    let commits: Vec<_> = report
        .commits
        .iter()
        .map(|c| json!({"bump": c.bump.to_string(), "rule": c.rule.as_str()}))
        .collect();
    Ok(
        json!({"nextVersion": next, "bump": report.bump.to_string(), "commits": commits, "markdown": notes.markdown}),
    )
}

fn full_object_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && is_object_id(id)
}

fn selected_version(
    input: &Input,
    baseline: Option<&StableVersion>,
    mut base: StableVersion,
) -> Result<String, String> {
    let prerelease = input.prerelease.trim();
    let channel = (!prerelease.is_empty())
        .then(|| prerelease.parse::<BuildChannel>())
        .transpose()?;
    let calver = input.version_scheme == VersionScheme::CalVer;
    let version_tags = if calver
        || matches!(
            channel,
            Some(BuildChannel::Nightly | BuildChannel::Candidate(_))
        ) {
        input.version_tags.as_str()
    } else {
        ""
    };
    let mut tags = Vec::new();
    for line in version_tags
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let mut fields = line.split_whitespace();
        let tag = fields.next().unwrap();
        let version = tag.strip_prefix('v').unwrap_or(tag);
        let id = fields.next().unwrap_or_default();
        if (ReleaseVersion::parse(version).is_none()
            && ReleaseVersion::parse_preview(version).is_none())
            || (!id.is_empty() && !full_object_id(id))
            || fields.next().is_some()
        {
            return Err(format!(
                "Enter a version and an optional full Git object ID for each tag. Invalid tag: {line}"
            ));
        }
        tags.push((version.to_owned(), id.to_ascii_lowercase()));
    }
    let utc_date = || {
        input.date.trim().parse::<UtcDate>().map_err(|_| {
            "Enter a valid UTC date in YYYY-MM-DD format for CalVer or nightly builds.".to_owned()
        })
    };
    if calver {
        base = utc_date()?.next_calver(
            baseline
                .iter()
                .map(|version| version.as_str())
                .chain(tags.iter().map(|(version, _)| version.as_str())),
        );
    }
    let Some(channel) = channel else {
        return Ok(base.to_string());
    };
    let scheme = input.version_scheme.implementation();
    scheme
        .validate_prerelease(&channel, Some(&base))
        .map_err(|error| error.message)?;
    let explicit_target = match channel {
        BuildChannel::Nightly | BuildChannel::Snapshot => input.target_id.trim(),
        BuildChannel::Candidate(_) => "",
    };
    let target = match explicit_target {
        "" => input
            .commits
            .last()
            .and_then(|entry| entry.id.as_deref())
            .filter(|id| full_object_id(id)),
        id if full_object_id(id) => Some(id),
        _ => {
            return Err("Enter a full 40- or 64-digit Git object ID for the target commit.".into());
        }
    }
    .map(str::to_ascii_lowercase);
    Ok(match channel {
        BuildChannel::Candidate(channel) => {
            let previous = scheme
                .highest_candidate(&base, &channel, &tags)
                .map(|(counter, id)| {
                    (
                        counter,
                        input.candidate_changed.unwrap_or(true) && target.as_deref() != Some(id),
                    )
                });
            scheme.prerelease(
                &base,
                Prerelease::Candidate {
                    channel: &channel,
                    previous,
                },
            )
        }
        BuildChannel::Nightly => {
            utc_date()?.nightly(&base, target.as_deref().unwrap_or("-"), &tags)
        }
        BuildChannel::Snapshot => snapshot(
            &base,
            target.as_deref().ok_or(
                "Enter the full Git object ID of the target commit to predict a snapshot.",
            )?,
        ),
    })
}

fn main() {
    let result = serde_json::from_reader(io::stdin().lock())
        .map_err(|e| e.to_string())
        .and_then(predict);
    println!("{}", result.unwrap_or_else(|error| json!({"error": error})));
}
