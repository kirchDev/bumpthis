//! One prediction per WASI instance. The browser supplies memory-backed stdio.
use bumpthis_core::{
    BuildChannel, Bump, BumpRules, CalVerPattern, HistoryEffect, Prerelease, ReleaseContext,
    ReleaseScheme, ReleaseVersion, ReleaseVersionError, RevertTarget, StableVersion, UtcDate,
    VersionScheme, VersionTarget, bump_history,
    changelog::render_grouped_changelog,
    parse,
    pull_request::{pull_request_trailer, squash_suffix},
    revert_markers::{is_object_id, revert_markers},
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
    calver_pattern: Option<String>,
    #[serde(default)]
    targets: Vec<VersionTarget>,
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
    let pattern = match (input.version_scheme, input.calver_pattern.as_deref()) {
        (VersionScheme::CalVer, Some(text)) => Some(
            text.parse::<CalVerPattern>()
                .map_err(|reason| format!("Invalid CalVer pattern '{text}': {reason}."))?,
        ),
        (VersionScheme::CalVer, None) => Some(CalVerPattern::default()),
        _ => None,
    };
    let scheme = pattern.as_ref().map_or_else(
        || input.version_scheme.implementation(),
        |pattern| input.version_scheme.with_pattern(pattern),
    );
    let baseline = if tag.is_empty() {
        None
    } else {
        Some(
            scheme
                .parse_stable(tag.strip_prefix('v').unwrap_or(tag))
                .ok_or(format!(
                    "Enter a stable base tag such as {}, or leave it empty for a first release.",
                    scheme.stable_example()
                ))?,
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
    let stage = scheme.stage(baseline.as_ref().unwrap_or(&scheme.zero()));
    let report = bump_history(history, stage, &rules);
    let version = selected_version(&input, scheme, pattern, baseline.as_ref(), report.bump)?;
    let next = version.as_deref();
    let mut version_targets = Vec::new();
    if let Some(next) = next.filter(|_| !input.targets.is_empty()) {
        let version = ReleaseVersion::parse_for_scheme(next, scheme)
            .or_else(|| ReleaseVersion::parse_preview_with(next, scheme))
            .ok_or("The scheme produced an invalid release version.")?;
        let mapping = BTreeMap::new();
        let mut targets = input.targets;
        targets.sort_unstable();
        targets.dedup();
        version_targets.extend(
            targets
                .into_iter()
                .map(|target| target.render(".", input.version_scheme, &version, &mapping)),
        );
    }
    let pulls = pull_requests(&input.commits);
    let notes = render_grouped_changelog(next, &report, |i| pulls[*i]);
    let commits: Vec<_> = report
        .commits
        .iter()
        .map(|c| json!({"bump": c.bump.to_string(), "rule": c.rule.as_str()}))
        .collect();
    Ok(
        json!({"nextVersion": next, "bump": report.bump.to_string(), "commits": commits, "markdown": notes.markdown, "versionTargets": version_targets}),
    )
}

fn full_object_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && is_object_id(id)
}

fn selected_version(
    input: &Input,
    scheme: &dyn ReleaseScheme,
    pattern: Option<CalVerPattern>,
    baseline: Option<&StableVersion>,
    bump: Bump,
) -> Result<Option<String>, String> {
    let prerelease = input.prerelease.trim();
    let channel = (!prerelease.is_empty())
        .then(|| prerelease.parse::<BuildChannel>())
        .transpose()?;
    if let Some(channel) = &channel {
        scheme
            .validate_prerelease(channel, None)
            .map_err(|error| error.message)?;
    }
    let needs_date = scheme.needs_date() || matches!(channel, Some(BuildChannel::Nightly));
    let needs_tags = scheme.needs_date()
        || matches!(
            channel,
            Some(BuildChannel::Nightly | BuildChannel::Candidate(_))
        );
    let date = (bump != Bump::None && needs_date)
        .then(|| {
            input.date.trim().parse::<UtcDate>().map_err(
                |_| "Enter a valid UTC date in YYYY-MM-DD format for CalVer or nightly builds.",
            )
        })
        .transpose()?;
    let mut tags = if bump != Bump::None && needs_tags {
        parse_version_tags(scheme, &input.version_tags)?
    } else {
        Vec::new()
    };
    if let Some(baseline) = baseline {
        tags.push((scheme.version_text(baseline).to_owned(), String::new()));
    }
    let base = scheme
        .next_release(
            bump,
            baseline,
            &scheme.default_initial(),
            ReleaseContext { date, tags: &tags },
        )
        .map_err(|error| match error {
            ReleaseVersionError::MissingDate => "Enter a UTC date for CalVer.".into(),
            ReleaseVersionError::ShortYear(date) => {
                format!("The UTC date {date} has an effective year before 2000 for the YY token.")
            }
        })?;
    let Some(base) = base else {
        return Ok(None);
    };
    let Some(channel) = channel else {
        let version = scheme.version_text(&base);
        if pattern.is_some_and(|pattern| !pattern.has_counter())
            && tags.iter().any(|(tag, _)| tag == version)
        {
            return Err(format!(
                "CalVer version {version} for period {version} would reuse tag 'v{version}'. Wait for the next period or add a counter to calver-pattern."
            ));
        }
        return Ok(Some(version.to_owned()));
    };
    scheme
        .validate_prerelease(&channel, Some(&base))
        .map_err(|error| error.message)?;
    Ok(Some(selected_prerelease(
        input, scheme, &base, channel, date, &tags,
    )?))
}

fn parse_version_tags(
    scheme: &dyn ReleaseScheme,
    version_tags: &str,
) -> Result<Vec<(String, String)>, String> {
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
        let parsed = scheme
            .parse_stable(version)
            .map(|stable| scheme.version_text(&stable).to_owned())
            .or_else(|| scheme.prerelease_tag(version).map(|text| text.into_owned()))
            .or_else(|| {
                ReleaseVersion::parse_preview_with(version, scheme).map(|_| version.to_owned())
            });
        let Some(parsed) =
            parsed.filter(|_| (id.is_empty() || full_object_id(id)) && fields.next().is_none())
        else {
            return Err(format!(
                "Enter a version and an optional full Git object ID for each tag. Invalid tag: {line}"
            ));
        };
        tags.push((parsed, id.to_ascii_lowercase()));
    }
    Ok(tags)
}

fn selected_prerelease(
    input: &Input,
    scheme: &dyn ReleaseScheme,
    base: &StableVersion,
    channel: BuildChannel,
    date: Option<UtcDate>,
    tags: &[(String, String)],
) -> Result<String, String> {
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
    let prerelease = match &channel {
        BuildChannel::Candidate(channel) => {
            let previous = scheme
                .highest_candidate(base, channel, tags)
                .map(|(counter, id)| {
                    (
                        counter,
                        input.candidate_changed.unwrap_or(true) && target.as_deref() != Some(id),
                    )
                });
            Prerelease::Candidate { channel, previous }
        }
        BuildChannel::Nightly => Prerelease::Nightly {
            date: date.expect("a nightly with a release needs a date"),
            target: target.as_deref().unwrap_or("-"),
            tags,
        },
        BuildChannel::Snapshot => Prerelease::Snapshot {
            target: target.as_deref().ok_or(
                "Enter the full Git object ID of the target commit to predict a snapshot.",
            )?,
        },
    };
    Ok(scheme.prerelease(base, prerelease))
}

fn main() {
    let result = serde_json::from_reader(io::stdin().lock())
        .map_err(|e| e.to_string())
        .and_then(predict);
    println!("{}", result.unwrap_or_else(|error| json!({"error": error})));
}
