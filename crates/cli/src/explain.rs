use bumpthis_core::{Bump, Diagnostic, Rule};

use crate::{
    prediction::ForecastArgs,
    prediction::{Prediction, predict},
};
use serde_json::{Value, json};

pub(super) fn deciding_commit(prediction: &Prediction) -> Option<&bumpthis_git::Commit> {
    if let Some(forced) = &prediction.overrides.forced {
        return prediction
            .state
            .commits
            .iter()
            .find(|commit| commit.id == forced.source);
    }
    let bump = prediction.report.bump;
    if bump == Bump::None || bump != prediction.bump {
        return None;
    }
    prediction
        .state
        .commits
        .iter()
        .zip(&prediction.report.commits)
        .find(|(_, decision)| decision.bump == bump)
        .map(|(commit, _)| commit)
}

fn json_data(prediction: &Prediction) -> Value {
    let commits: Vec<_> = prediction
        .state
        .commits
        .iter()
        .zip(&prediction.report.commits)
        .map(|(commit, decision)| {
            let (number, strategy, evidence) = prediction.state.pull_requests.attribution(commit);
            let mut item = json!({
                "pullRequest": number,
                "strategy": strategy.as_str(),
                "evidence": evidence,
                "id": commit.id,
                "shortId": commit.short_id,
                "subject": commit.subject,
                "bump": decision.bump.to_string(),
                "rule": decision.rule.as_str(),
                "conventional": decision.commit.is_ok(),
            });
            if let Some(plugin) = &decision.plugin {
                item["plugin"] = json!(plugin);
            }
            item
        })
        .collect();
    let mut data = prediction.json_summary();
    if let Some(reason) = prediction.candidate_reason() {
        data["candidateReason"] = json!(reason);
    }
    if let Some(name) = &prediction.deciding_member {
        data["decidingMember"] = json!(name);
    }
    if !prediction.dependency_paths.is_empty() {
        data["dependencyPaths"] = json!(prediction.dependency_paths);
    }
    if !prediction.skipped_dependency_updates.is_empty() {
        data["skippedDependencyUpdates"] = json!(prediction.skipped_dependency_updates);
    }
    if !prediction.detection.is_empty() {
        data["detection"] = json!(prediction.detection);
    }
    if !prediction.version_targets.is_empty() {
        data["versionTargets"] = json!(prediction.version_targets);
    }
    if !prediction.state.ignored_tags.is_empty() {
        data["ignoredTags"] = json!(prediction.state.ignored_tags);
    }
    data["commits"] = Value::Array(commits);
    data["decidingCommit"] = json!(deciding_commit(prediction).map(|commit| &commit.id));
    data
}

pub fn document(args: ForecastArgs) -> Result<Value, Value> {
    predict(args, "explain")
        .map(|prediction| crate::output::success_document("explain", json_data(&prediction)))
        .map_err(|error| crate::output::failure_document("explain", &error))
}

pub fn run(args: crate::notes::Args, json: bool) -> Result<(), Diagnostic> {
    let prediction = args.predict("explain")?;
    if json {
        crate::output::success("explain", json_data(&prediction));
        return Ok(());
    }
    for note in &prediction.detection {
        println!("{note}");
    }
    for diagnostic in &prediction.state.ignored_tags {
        println!("{}", diagnostic.message);
    }
    for (commit, decision) in prediction
        .state
        .commits
        .iter()
        .zip(&prediction.report.commits)
    {
        let bump = decision.bump;
        let rule = decision.rule.as_str();
        let classification = if decision.plugin.is_none()
            && decision.commit.is_err()
            && decision.rule != Rule::NonConventional
        {
            ", non-conventional"
        } else {
            ""
        };
        let plugin = decision
            .plugin
            .as_ref()
            .map(|name| format!(", plugin {name}"))
            .unwrap_or_default();
        println!(
            "{}  {}  {bump} ({rule}{classification}{plugin})",
            commit.short_id, commit.subject
        );
    }
    for commit in &prediction.state.commits {
        let (number, strategy, evidence) = prediction.state.pull_requests.attribution(commit);
        let source = number.map_or_else(|| "strategy".into(), |n| format!("PR #{n}"));
        println!(
            "{}  {source}: {} ({evidence})",
            commit.short_id,
            strategy.as_str()
        );
    }
    if let Some(commit) = deciding_commit(&prediction) {
        println!("Deciding commit: {}  {}", commit.short_id, commit.subject);
    }
    if let Some(name) = &prediction.deciding_member {
        println!("Deciding member: {name}");
    }
    for path in &prediction.dependency_paths {
        println!("Dependency: {}", path.join(" -> "));
    }
    for entry in &prediction.skipped_dependency_updates {
        println!("{}", entry.summary());
    }
    if let Some(reason) = prediction.candidate_reason() {
        println!("{reason}");
    }
    prediction.print_summary();
    for target in &prediction.version_targets {
        println!("{}", target.summary());
    }
    Ok(())
}
