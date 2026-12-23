//! Find the issues that released pull requests into an integration branch fix.
use super::comments::Mode;
use crate::changelog::{LinkBase, closing_issues};
use crate::release_pr::{Provider, forge_error};
use bumpthis_core::Diagnostic;
use bumpthis_forge::{NamedIssue, ReleaseComments, ReleasePulls, ReleasedPull};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::collections::{BTreeMap, BTreeSet};

/// Map each issue to close to the released entries of the pull requests that name it.
/// An issue waits while it might miss an entry of a change that could not be read.
pub(super) fn plan(
    client: &dyn ReleasePulls,
    forge: &ReleaseComments,
    pulls: &[&(ReleasedPull, BTreeSet<String>)],
    mut unread: BTreeSet<String>,
    mode: &mut Mode,
) -> Result<BTreeMap<u64, BTreeSet<String>>, Diagnostic> {
    let provider = match forge {
        ReleaseComments::GitLab(..) => Provider::Gitlab,
        _ => Provider::Github,
    };
    let remote = client.git_remote().map_err(forge_error)?;
    let links = LinkBase::new(&remote.repository, provider);
    let mut named = BTreeMap::<u64, (Vec<&ReleasedPull>, BTreeSet<String>)>::new();
    for (pull, entries) in pulls {
        let number = pull.number;
        let mut texts = vec![pull.body.clone()];
        match forge.commit_messages(number) {
            Ok((messages, cut)) => {
                if cut {
                    mode.deferred(format!(
                        "Released issues: GitHub lists only the first {} commits of pull request #{number}, so later closing keywords are missed.",
                        messages.len()
                    ));
                }
                texts.extend(messages);
            }
            Err(error) => {
                unread.extend(entries.iter().cloned());
                mode.deferred(format!(
                    "Released issues: cannot read the commits of pull request #{number}: {error}"
                ));
            }
        }
        let issues: BTreeSet<_> = texts
            .iter()
            .flat_map(|text| closing_issues(&without_code_and_comments(text), &links, true))
            .collect();
        for issue in issues {
            let (pulls, released) = named.entry(issue).or_default();
            pulls.push(pull);
            released.extend(entries.iter().cloned());
        }
    }
    let mut closures = BTreeMap::new();
    for (issue, (pulls, entries)) in named {
        match forge.named_issue(issue, &pulls) {
            Ok(NamedIssue::Open) if unread.is_subset(&entries) => {
                closures.insert(issue, entries);
            }
            Ok(NamedIssue::Open) => mode.deferred(format!(
                "Issue #{issue} stays open: its list of released components may be incomplete."
            )),
            Ok(NamedIssue::Closed) => mode.done(format!("Close issue #{issue}")),
            Ok(NamedIssue::Reopened) => mode.done(format!(
                "Leave issue #{issue} open: it was reopened after its pull request merged"
            )),
            Ok(NamedIssue::Elsewhere) => {}
            Err(error) => mode.deferred(format!(
                "Released issues: cannot read issue #{issue}, so it stays open: {error}"
            )),
        }
    }
    Ok(closures)
}

/// Mask what a forge does not search for closing keywords in Markdown.
fn without_code_and_comments(markdown: &str) -> String {
    // No keyword or reference matches across this character.
    const MASK: &str = "\u{fffd}";
    let mut text = markdown.to_owned();
    let code: Vec<_> = Parser::new_ext(markdown, Options::empty())
        .into_offset_iter()
        .filter(|(event, _)| matches!(event, Event::Code(_) | Event::Start(Tag::CodeBlock(_))))
        .map(|(_, range)| range)
        .collect();
    for range in code.into_iter().rev() {
        text.replace_range(range, MASK);
    }
    for (open, close) in [("<!--", "-->"), ("<pre", "</pre>"), ("<code", "</code>")] {
        while let Some(start) = text.to_ascii_lowercase().find(open) {
            let end = text[start..]
                .to_ascii_lowercase()
                .find(close)
                .map_or(text.len(), |end| start + end + close.len());
            text.replace_range(start..end, MASK);
        }
    }
    text
}
