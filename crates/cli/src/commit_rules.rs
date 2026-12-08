use bumpthis_config::{
    Config,
    commit_rules::{Classification, CommitRules},
};
use bumpthis_core::{
    BumpReport, BumpRules, Commit, Diagnostic, NonConventional, Rule, VersionStage, bump_history,
    parse,
};
use bumpthis_git::{CommitKind, ReleaseState};

pub struct ClassifiedMessage {
    pub parsed: Result<Commit, NonConventional>,
    pub translated: bool,
}

pub fn classify(
    message: &str,
    plugin: Option<&CommitRules>,
) -> Result<ClassifiedMessage, Diagnostic> {
    let classification = match plugin {
        Some(plugin) => plugin.classify(message)?,
        None => Classification::Pass,
    };
    let translated = !matches!(classification, Classification::Pass);
    let parsed = match classification {
        Classification::Pass => parse(message),
        Classification::Ignore => Err(NonConventional {
            message: message.into(),
        }),
        Classification::Classified(commit) => Ok(commit),
    };
    Ok(ClassifiedMessage { parsed, translated })
}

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
        let selected = if state.corrections.corrected.contains(&commit.id)
            || matches!(
                commit.kind,
                CommitKind::OverrideOnly
                    | CommitKind::Merge {
                        resolution_change: false
                    }
            ) {
            None
        } else {
            Some(plugin)
        };
        let ClassifiedMessage {
            parsed,
            translated: attributed,
        } = classify(&commit.message, selected)?;
        if attributed {
            translated.push(index);
        }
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

pub fn replacement_entries(
    lines: &[String],
    id: &str,
    stage: VersionStage,
    rules: &BumpRules,
) -> Result<BumpReport<String>, Diagnostic> {
    let mut entries = Vec::new();
    for line in lines {
        let commit = parse(line).map_err(|_| Diagnostic::new(
            "release.invalid_override",
            format!("Invalid commit override line '{line}'."),
            "Put one Conventional Commit header per line between BEGIN_COMMIT_OVERRIDE and END_COMMIT_OVERRIDE.",
        ))?;
        entries.push((id.to_owned(), Ok(commit)));
    }
    Ok(bumpthis_core::bump(entries, stage, rules))
}
