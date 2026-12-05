//! One prediction per WASI instance. The browser supplies memory-backed stdio.
use bumpthis_core::{
    BumpRules, HistoryEffect, RevertTarget, StableVersion, VersionStage, bump_history,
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
    let tag = input.base_tag.trim();
    let baseline = if tag.is_empty() {
        None
    } else {
        Some(
            StableVersion::parse(tag.strip_prefix('v').unwrap_or(tag)).ok_or(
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
        .map_or(VersionStage::BelowOne, StableVersion::stage);
    let report = bump_history(history, stage, &rules);
    let version = StableVersion::next_release(
        baseline.as_ref(),
        &StableVersion::parse("0.1.0").unwrap(),
        report.bump,
    );
    let next = version.as_ref().map(StableVersion::as_str);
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

fn main() {
    let result = serde_json::from_reader(io::stdin().lock())
        .map_err(|e| e.to_string())
        .and_then(predict);
    println!("{}", result.unwrap_or_else(|error| json!({"error": error})));
}
