//! Rebuild promotion edits from the candidate's published, frozen sections.
use super::{invalid, publications};
use crate::release_pr::{
    forge_error,
    plan::{destinations, pull_section, release_edits},
};
use bumpthis_core::{Diagnostic, UtcDate};
use bumpthis_forge::{Branch, IntegratedRelease, ObjectId, ReleasePulls};
use std::collections::BTreeMap;

pub(crate) struct Promotion {
    pub api_checks: BTreeMap<String, String>,
    pub signoff: Option<String>,
    pub candidate: ObjectId,
    pub edits: bumpthis_forge::ReleaseEdits,
    pub pull_notes: Vec<String>,
}

pub(crate) fn plan(
    client: &dyn ReleasePulls,
    branch: &Branch,
    number: u64,
    parent: &ObjectId,
    date: &str,
    owners: Option<&[String]>,
    mut preview: Option<&mut crate::dry_run::Plan>,
) -> Result<Promotion, Diagnostic> {
    date.parse::<UtcDate>().map_err(invalid)?;
    let pull = client.merged_pull(number, branch).map_err(forge_error)?;
    if &pull.integrated != parent {
        return Err(invalid(
            "Promotion must start at the verified candidate revision.",
        ));
    }
    let repo = client
        .git_remote()
        .map_err(forge_error)?
        .integrated_release(branch, &pull)
        .map_err(forge_error)?;
    let config = bumpthis_config::load_at_revision(repo.path(), parent.as_str())?;
    let paths = destinations(&config)?;
    let mut versions = BTreeMap::new();
    let mut notes = BTreeMap::<&str, Vec<String>>::new();
    let mut pull_notes = Vec::new();
    let candidate = publications(client, &repo)?;
    for publication in candidate.releases {
        if !publication.attachments.is_empty()
            || candidate.verification.sign_tags
            || candidate
                .verification
                .artifacts
                .contains_key(&publication.name)
        {
            if let Some(plan) = preview.as_deref_mut() {
                super::preview::publication(
                    client,
                    &repo,
                    &publication,
                    &candidate.verification,
                    true,
                    plan,
                )?;
            } else {
                super::verification::reconcile(
                    client,
                    &repo,
                    &publication,
                    &candidate.verification,
                    bumpthis_forge::PublicationMode::VerifyOnly,
                )?;
            }
        } else {
            client
                .verify_candidate(&publication.tag, parent, publication.text())
                .map_err(forge_error)?;
        }
        let name = &publication.name;
        let section = publication.section;
        let stable = section
            .version
            .candidate_base()
            .ok_or_else(|| invalid("The selected release is not a numbered candidate."))?;
        let (_, entries) = section
            .markdown
            .split_once('\n')
            .expect("verified dated notes");
        let prefix = if config.changelog_aggregation.is_some() && name != "." {
            format!("{name} ")
        } else {
            String::new()
        };
        let path = paths
            .get(name)
            .ok_or_else(|| invalid("Candidate component is missing at the promotion revision."))?;
        let date =
            bumpthis_config::changelog::format_date(date, config.changelog_date_format(name))?;
        let section = format!("# {prefix}{stable} ({date})\n{entries}");
        pull_notes.push(pull_section(&config, name, &section));
        notes.entry(path).or_default().push(section);
        versions.insert(publication.name, stable.into());
    }
    let edits = release_edits(
        repo.path(),
        parent.as_str(),
        &config,
        &versions,
        notes,
        owners,
    )?;
    Ok(Promotion {
        api_checks: repo.api_checks,
        signoff: config.signoff,
        candidate: repo.commit,
        edits,
        pull_notes,
    })
}

pub(super) fn verify(
    client: &dyn ReleasePulls,
    branch: &Branch,
    repo: &IntegratedRelease,
    requested: Option<u64>,
    date: &str,
    preview: Option<&mut crate::dry_run::Plan>,
) -> Result<(), Diagnostic> {
    if repo.promotion != requested {
        return Err(invalid(
            "Publishing a promotion requires --promote with the candidate PR recorded in the managed commit.",
        ));
    }
    if let Some(number) = requested {
        let promotion = plan(client, branch, number, &repo.parent, date, None, preview)?;
        repo.verify_promotion(&promotion.candidate, &promotion.edits)
            .map_err(forge_error)?;
    }
    Ok(())
}
