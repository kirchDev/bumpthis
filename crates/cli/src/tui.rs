//! Interactive approval of one release operation, using the same plans as the write commands.
use crate::release::VerifiedRelease;
use crate::release_pr::{self, Connection, PlanArgs, forge_error, plan::Plan};
use bumpthis_core::Diagnostic;
use bumpthis_forge::{Branch, PullRequest, ReleaseSnapshot};
use std::io::{self, Write};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    connection: Connection,
    #[command(flatten)]
    plan: PlanArgs,
    /// Review tags and releases for this merged release PR instead of preparing a PR.
    #[arg(long, conflicts_with_all = ["date", "workspace_owner", "accept_summary", "clear_summaries","prerelease"])]
    pr: Option<u64>,
}

// Repository text is data even when it contains terminal escape sequences.
fn display(text: &str) -> String {
    text.escape_debug().to_string()
}

fn answer(prompt: &str) -> Result<String, Diagnostic> {
    fn io_error(error: io::Error) -> Diagnostic {
        Diagnostic::new(
            "tui.io",
            error.to_string(),
            "Run again with terminal input and output available.",
        )
    }
    println!("{prompt} Type yes to confirm, or press Enter to cancel.");
    io::stdout().flush().map_err(io_error)?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer).map_err(io_error)?;
    Ok(answer.trim().to_owned())
}

fn review_pull(
    snapshot: &ReleaseSnapshot,
    pull: Option<&PullRequest>,
    plan: &Plan,
) -> Result<bool, Diagnostic> {
    let pending: Vec<_> = plan
        .predictions
        .iter()
        .filter(|(_, prediction)| prediction.version.is_some())
        .collect();
    if pending.is_empty() {
        println!("No release pending.");
        return Ok(false);
    }
    println!("Pending releases at {}", snapshot.target.as_str());
    for (index, (name, prediction)) in pending.iter().enumerate() {
        println!(
            "{}. {}  {} -> {} ({})",
            index + 1,
            display(name),
            prediction.state.current_version(),
            prediction.version_text().unwrap(),
            prediction.bump
        );
        if let Some(member) = &prediction.deciding_member {
            println!("  Linked release decided by {}", display(member));
        }
        if let Some(commit) = crate::explain::deciding_commit(prediction) {
            println!("  {}  {}", commit.short_id, display(&commit.subject));
        } else if prediction
            .deciding_member
            .as_ref()
            .is_none_or(|member| member == *name)
        {
            println!("  Required by a pending dependency release");
        }
    }
    if let Some(head) = &snapshot.previous {
        println!("Managed branch at {}", head.as_str());
    }
    let prompt = match pull {
        Some(pr) => format!("Refresh release pull request #{}?", pr.number),
        None => "Create the release pull request?".into(),
    };
    loop {
        println!("Enter a component number to inspect its commits.");
        let input = answer(&prompt)?;
        let Ok(number) = input.parse::<usize>() else {
            return Ok(input == "yes");
        };
        let Some((name, prediction)) = number.checked_sub(1).and_then(|i| pending.get(i)) else {
            println!("Choose a component from 1 to {}.", pending.len());
            continue;
        };
        println!("Commits for {}", display(name));
        for (commit, effect) in prediction
            .state
            .commits
            .iter()
            .zip(&prediction.report.commits)
        {
            println!(
                "  {}  {}  {} ({})",
                commit.short_id,
                display(&commit.subject),
                effect.bump,
                effect.rule.as_str()
            );
        }
    }
}

pub fn run(args: Args, json: bool) -> Result<(), Diagnostic> {
    if json {
        return Err(Diagnostic::new(
            "tui.interactive",
            "The release UI requires interactive output.",
            "Run tui without --json.",
        ));
    }
    if let Some(number) = args.pr {
        return review_merge(&args.connection, number);
    }
    release_pr::reconcile(
        args.connection,
        args.plan,
        false,
        None,
        Some(review_pull),
        None,
        false,
    )
}

fn review_merge(connection: &Connection, number: u64) -> Result<(), Diagnostic> {
    let base = Branch::new(&connection.target).map_err(forge_error)?;
    let client = connection.client().map_err(forge_error)?;
    let read = || {
        VerifiedRelease::load(
            client.as_ref(),
            &base,
            number,
            None,
            Vec::new(),
            connection.github_release_only,
            None,
        )
    };
    let mut release = read()?;
    loop {
        println!(
            "Merged release pull request #{number} at {}",
            release.repo.commit.as_str()
        );
        let cloud = client.bitbucket_cloud().is_some();
        let kind = if cloud {
            "annotated tag"
        } else {
            "annotated tag and forge release"
        };
        for tag in release.tags() {
            println!("  {} ({kind})", display(tag.as_str()));
        }
        for name in release.notifications.keys() {
            println!("  Notify {}", display(name));
        }
        let prompt = if cloud {
            "Publish these tags and configured registry packages?"
        } else {
            "Publish these tags and releases?"
        };
        if answer(prompt)? != "yes" {
            return Ok(());
        }
        let current = read()?;
        if current.same_forge_release(&release) {
            let (notifications, urls) = current.publish_forge(client.as_ref())?;
            notifications.print(true);
            if cloud || !current.has_packages() {
                current.run_after_publication(urls.len())?;
                current.comment(client.as_ref(), &urls);
            }
            let tags: Vec<_> = current.tags().map(|tag| tag.as_str()).collect();
            println!(
                "Released {} at {}.",
                tags.join(", "),
                current.repo.commit.as_str()
            );
            return Ok(());
        }
        println!("The verified release changed. Review the updated release.");
        release = current;
    }
}
