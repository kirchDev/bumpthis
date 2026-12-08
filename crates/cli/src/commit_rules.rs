use bumpthis_config::{Config, commit_rules::Classification};
use bumpthis_core::{
    BumpReport, BumpRules, Diagnostic, NonConventional, Rule, VersionStage, bump_history, parse,
};
use bumpthis_git::{CommitKind, ReleaseState};

pub fn score(
    state: &ReleaseState,
    stage: VersionStage,
    rules: &BumpRules,
    config: &Config,
) -> Result<BumpReport<String>, Diagnostic> {
    let Some(plugin) = config.commit_rules()? else {
        return Ok(state.bump(stage, rules));
    };
    let mut history = Vec::with_capacity(state.commits.len());
    let mut translated = Vec::new();
    for (index, commit) in state.commits.iter().enumerate() {
        let classification = if state.corrections.corrected.contains(&commit.id)
            || matches!(
                commit.kind,
                CommitKind::OverrideOnly
                    | CommitKind::Merge {
                        resolution_change: false
                    }
            ) {
            Classification::Pass
        } else {
            plugin.classify(&commit.message)?
        };
        let parsed = match classification {
            Classification::Pass => parse(&commit.message),
            Classification::Ignore => {
                translated.push(index);
                Err(NonConventional {
                    message: commit.message.clone(),
                })
            }
            Classification::Classified(parsed) => {
                translated.push(index);
                Ok(parsed)
            }
        };
        let effect = state.history_effect(commit, parsed.is_ok());
        history.push((commit.id.clone(), parsed, effect));
    }
    let mut report = bump_history(history, stage, rules);
    for index in translated {
        let decision = &mut report.commits[index];
        decision.plugin = Some(plugin.name().into());
        if decision.rule == Rule::NonConventional {
            decision.rule = Rule::PluginIgnored;
        }
    }
    Ok(report)
}
