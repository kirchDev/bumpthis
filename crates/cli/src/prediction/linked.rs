use std::collections::{BTreeMap, BTreeSet};

use bumpthis_config::Config;
use bumpthis_core::Diagnostic;
use bumpthis_git::TagFormat;
use serde::Serialize;

use super::{BuildArgs, Bump, Prediction};

pub fn validate_baselines<'a>(
    group: &str,
    members: &[String],
    baseline: impl Fn(&str) -> Option<&'a str>,
) -> Result<(), Diagnostic> {
    if members
        .iter()
        .any(|name| baseline(name) != baseline(&members[0]))
    {
        let versions = members
            .iter()
            .map(|name| format!("{name} = {}", baseline(name).unwrap_or("untagged")))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(Diagnostic::new(
            "release.inconsistent_baselines",
            format!("Linked group '{group}' has inconsistent release baselines: {versions}."),
            "Check each member's tag-template and align the reachable stable release tags before retrying.",
        ));
    }
    Ok(())
}

pub(super) fn apply(
    path: &std::path::Path,
    config: &Config,
    predictions: &mut BTreeMap<String, Prediction>,
    build: &BuildArgs,
    upstream: &BTreeMap<String, BTreeSet<String>>,
) -> Result<(), Diagnostic> {
    for (group, members) in &config.linked_groups {
        validate_baselines(group, members, |name| {
            predictions[name]
                .state
                .last_release
                .as_ref()
                .map(|r| r.version.as_str())
        })?;
        let forced = members
            .iter()
            .rev()
            .filter_map(|name| {
                predictions[name]
                    .overrides
                    .forced
                    .as_ref()
                    .map(|version| (name, version))
            })
            .max_by(|(_, a), (_, b)| a.version.precedence(&b.version))
            .map(|(name, _)| name);
        let deciding = forced
            .or_else(|| {
                members
                    .iter()
                    .rev()
                    .max_by_key(|name| (predictions[*name].bump, predictions[*name].report.bump))
            })
            .expect("validated nonempty group");
        let winner = &predictions[deciding];
        let bump = winner.bump;
        if bump == Bump::None {
            continue;
        }
        let calendar =
            config.components[deciding].version_scheme == bumpthis_core::VersionScheme::CalVer;
        let build = winner.effective_build(build);
        let mut tags = Vec::new();
        if calendar || build.prerelease.is_some() {
            for name in members {
                tags.extend_from_slice(&predictions[name].state.version_tags);
            }
        }
        let version = if calendar && forced.is_none() {
            Some(
                super::target_date(&winner.state, build.date)?
                    .next_calver(tags.iter().map(|(v, _)| v)),
            )
        } else {
            winner.version.clone()
        };
        let candidate = super::build_candidate(
            path,
            members
                .iter()
                .flat_map(|name| predictions[name].candidate_changes(upstream.get(name))),
            &build,
            version.as_ref(),
            &winner.state,
            &tags,
        )?;
        let winning_override = winner.overrides.forced.clone();
        let conflicting = members.iter().any(|name| {
            let other = &predictions[name].overrides;
            other.conflict
                || other.forced.as_ref().is_some_and(|forced| {
                    winning_override
                        .as_ref()
                        .is_some_and(|winner| winner.version != forced.version)
                })
        });
        for name in members {
            let prediction = predictions.get_mut(name).expect("configured member");
            if let Some(forced) = &winning_override {
                prediction.overrides.forced = Some(forced.clone());
                prediction.overrides.conflict = conflicting;
                if name != deciding {
                    prediction.overrides.evidence.push(format!(
                        "Linked component {deciding} selects Release-As {} from {}.",
                        forced.version, forced.source
                    ));
                }
            }
            prediction.bump = bump;
            prediction.version = version.clone();
            prediction.candidate = candidate.clone();
            prediction.deciding_member = Some(deciding.clone());
        }
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupRelease {
    pub group: String,
    pub next_version: String,
    pub members: Vec<MemberTag>,
}

#[derive(Serialize)]
pub struct MemberTag {
    pub component: String,
    pub tag: String,
}

pub fn release_plan<'a>(
    config: &Config,
    version_of: impl Fn(&str) -> Option<&'a str>,
) -> Result<Vec<GroupRelease>, Diagnostic> {
    let mut plan = Vec::new();
    for (group, names) in &config.linked_groups {
        let first = version_of(&names[0]);
        if names.iter().any(|name| version_of(name) != first) {
            return Err(Diagnostic::new(
                "release.inconsistent_versions",
                format!("Linked group '{group}' has inconsistent release versions."),
                "Check the versions and dated notes for every linked member.",
            ));
        }
        let Some(version) = first else {
            continue;
        };
        let mut members = Vec::new();
        for name in names {
            let format =
                TagFormat::for_component(Some(name), Some(&config.components[name].tag_template))?;
            members.push(MemberTag {
                component: name.clone(),
                tag: format.tag(version),
            });
        }
        plan.push(GroupRelease {
            group: group.clone(),
            next_version: version.into(),
            members,
        });
    }
    Ok(plan)
}
