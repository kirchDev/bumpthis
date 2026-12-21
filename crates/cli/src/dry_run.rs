use bumpthis_core::Diagnostic;
use serde::Serialize;
use std::process::ExitCode;

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    Done,
    Planned,
    Blocked,
    NotVerifiable,
}

impl State {
    pub fn from_done(done: bool) -> Self {
        if done { Self::Done } else { Self::Planned }
    }
}

#[derive(Serialize)]
struct Step {
    action: String,
    state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<String>,
}

#[derive(Default, Serialize)]
pub(crate) struct Plan {
    pub revision: Option<String>,
    steps: Vec<Step>,
    #[serde(rename = "versionTargets", skip_serializing_if = "Vec::is_empty")]
    version_targets: Vec<bumpthis_core::TargetVersion>,
    #[serde(
        rename = "skippedDependencyUpdates",
        skip_serializing_if = "Vec::is_empty"
    )]
    skipped_dependency_updates: Vec<bumpthis_config::version_files::SkippedDependencyUpdate>,
}

impl Plan {
    pub fn add(&mut self, state: State, action: impl Into<String>) {
        self.steps.push(Step {
            action: action.into(),
            state,
            content: None,
        });
    }

    pub fn file_change(&mut self, state: State, path: &str, content: Option<&str>) {
        let verb = if content.is_some() { "Edit" } else { "Remove" };
        self.steps.push(Step {
            action: format!("{verb} {path}"),
            state,
            content: content.map(str::to_owned),
        });
    }

    pub fn capabilities(
        client: &dyn bumpthis_forge::ReleasePulls,
        required: &[bumpthis_forge::Capability],
        preview: Option<&mut Self>,
    ) -> Result<(), Diagnostic> {
        if let Some(plan) = preview {
            let available = client
                .capabilities()
                .map_err(crate::release_pr::forge_error)?;
            for capability in required {
                if !available.contains(capability) {
                    plan.add(
                        State::Blocked,
                        format!("Forge capability unavailable: {capability:?}"),
                    );
                }
            }
            Ok(())
        } else {
            client
                .require(required)
                .map_err(crate::release_pr::forge_error)
        }
    }

    pub fn version_targets(&mut self, targets: &[bumpthis_core::TargetVersion]) {
        for target in targets {
            let state = if target.blocker.is_some() {
                State::Blocked
            } else {
                State::Planned
            };
            self.add(state, target.summary());
        }
        self.version_targets.extend_from_slice(targets);
    }

    pub fn skipped_dependency_updates(
        &mut self,
        entries: Vec<bumpthis_config::version_files::SkippedDependencyUpdate>,
    ) {
        for entry in &entries {
            self.add(State::Done, entry.summary());
        }
        self.skipped_dependency_updates.extend(entries);
    }

    pub fn blocker(&self) -> Option<&str> {
        self.steps
            .iter()
            .find(|step| step.state == State::Blocked)
            .map(|step| step.action.as_str())
    }

    pub fn run(
        command: &str,
        json: bool,
        inspect: impl FnOnce(&mut Plan) -> Result<(), Diagnostic>,
    ) -> ExitCode {
        let mut plan = Plan::default();
        if let Err(err) = inspect(&mut plan) {
            plan.add(State::Blocked, err.to_string());
        }
        let blocked = plan.blocker().is_some();
        if json {
            crate::output::success(command, serde_json::json!(plan));
        } else {
            println!(
                "{command} ({})",
                plan.revision.as_deref().unwrap_or("revision unavailable")
            );
            for step in plan.steps {
                let state = match step.state {
                    State::Done => "done",
                    State::Planned => "planned",
                    State::Blocked => "blocked",
                    State::NotVerifiable => "not verifiable",
                };
                println!("[{state}] {}", step.action);
                if let Some(content) = step.content {
                    println!("{content}");
                }
            }
        }
        if blocked {
            ExitCode::from(2)
        } else {
            ExitCode::SUCCESS
        }
    }
}
