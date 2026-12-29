use super::{Args, Publication, VerifiedRelease, notifications, verification};
use crate::{
    dry_run::{Plan, State},
    release_pr::forge_error,
};
use bumpthis_config::Verification;
use bumpthis_core::Diagnostic;
use bumpthis_forge::{IntegratedRelease, PublicationMode, ReleasePulls};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    AllSteps,
    /// All steps for a release commit that the write creates, with an ID unknown until then.
    NewCommit,
    PublicationRequirements,
}

pub(super) enum Inspection<'a> {
    Preview,
    VerifyOnly,
    /// Inspect the private input snapshot and retain the operation for reconciliation.
    GitLabWrite(&'a mut PublicationMode),
}

pub(super) struct PublicRelease {
    pending: bool,
    missing_link: bool,
}

pub(crate) fn preview(args: Args, plan: &mut Plan) -> Result<(), Diagnostic> {
    let client = args.connection.client().map_err(forge_error)?;
    let mut release = VerifiedRelease::load(
        client.as_ref(),
        &args.connection,
        args.pr,
        args.promote,
        args.resend,
        args.integration_branches_only,
        Some(plan),
    )?;
    release.select_packages(client.as_ref(), args.defer_packages, args.packages_only)?;
    if args.integration_branches_only {
        return release.integration_only(client.as_ref(), Some(plan));
    }
    if args.packages_only.is_some() {
        release.verify_published(client.as_ref())?;
        release.packages.preview(&release.repo, plan, true);
        return Ok(());
    }
    existing(client.as_ref(), &release, plan, Scope::AllSteps).map(|_| ())
}

pub(super) fn existing(
    client: &dyn ReleasePulls,
    release: &VerifiedRelease,
    plan: &mut Plan,
    scope: Scope,
) -> Result<usize, Diagnostic> {
    let bitbucket = client.bitbucket_cloud().is_some();
    let resend = !release.resend.is_empty();
    for target in &release.resend {
        if !release.notifications.contains_key(target) {
            plan.add(
                State::Blocked,
                format!("Unknown notification target '{target}'"),
            );
        }
    }
    if !resend {
        for name in verification::input_names(&release.releases, &release.verification) {
            let action = format!("Snapshot attachment input {name}");
            let input = verification::setting("BUMPTHIS_ARTIFACT_DIR")
                .and_then(|dir| verification::regular_input(std::path::Path::new(&dir), &name));
            match input {
                Ok(_) => plan.add(State::Planned, action),
                Err(err) => plan.add(State::Blocked, format!("{action}: {}", err.message)),
            }
        }
    }
    let mut notify = false;
    let mut public_releases = 0;
    let mut missing_link = None;
    let target = if scope == Scope::NewCommit {
        "the new release commit"
    } else {
        release.repo.commit.as_str()
    };
    for item in &release.releases {
        plan.version_targets(&item.version_targets);
        let outcome = publication(
            client,
            &release.repo,
            target,
            item,
            &release.verification,
            if resend {
                Inspection::VerifyOnly
            } else {
                Inspection::Preview
            },
            plan,
        );
        match outcome {
            Ok(Some(public)) => {
                public_releases += 1;
                notify = public.pending || resend || (bitbucket && notify);
                if public.missing_link {
                    missing_link.get_or_insert(item.tag.as_str());
                }
            }
            Ok(None) => (),
            Err(err) => plan.add(
                State::Blocked,
                format!("{}: {}", item.tag.as_str(), err.message),
            ),
        }
        if !resend && let Some(alias) = &item.major_tag {
            let at = release.repo.tag_object(alias).map_err(forge_error)?;
            plan.add(
                State::from_done(at.as_deref() == Some(release.repo.commit.as_str())),
                format!("Move major tag {}", alias.as_str()),
            );
        }
    }
    if bitbucket {
        release.packages.preview(&release.repo, plan, !resend);
    }
    if scope != Scope::PublicationRequirements {
        for (name, &service) in &release.notifications {
            if resend && !release.resend.contains(name) {
                continue;
            }
            if !notify {
                plan.add(
                    State::Done,
                    format!("Skip automatic notification to {name}"),
                );
            } else if notifications::configured(name, service) {
                plan.add(State::Planned, format!("Send notification to {name}"));
            } else {
                plan.add(
                    State::Blocked,
                    format!("Check notification settings for {name}"),
                );
            }
        }
    }
    if !resend {
        if !bitbucket {
            release.packages.preview(&release.repo, plan, true);
        }
        if scope != Scope::PublicationRequirements
            && let Some(command) = release.publication_command(public_releases)
        {
            crate::release_commands::preview(plan, State::Planned, "After publication", command);
        }
        let tasks = if scope == Scope::PublicationRequirements {
            Default::default()
        } else {
            release.fast_forward(client, public_releases, Some((plan, target)));
            release.follow_up(client, public_releases)
        };
        if let Some(reason) = tasks.closing_unavailable {
            plan.add(State::Done, format!("Leave released issues open: {reason}"));
        }
        if tasks.any() {
            if let Some(tag) = missing_link {
                plan.add(
                    State::Done,
                    format!("Skip release comments: Missing release link for {tag}."),
                );
            } else if let Err(err) =
                super::comments::run(release, client, tasks, super::comments::Mode::Preview(plan))
            {
                plan.add(
                    State::NotVerifiable,
                    format!("Release comments: {}", err.message),
                );
            }
        }
        plan.add(State::NotVerifiable, "Forge write permissions");
    }
    Ok(public_releases)
}

pub(super) fn publication(
    client: &dyn ReleasePulls,
    repo: &IntegratedRelease,
    target: &str,
    item: &Publication,
    policy: &Verification,
    inspection: Inspection<'_>,
    plan: &mut Plan,
) -> Result<Option<PublicRelease>, Diagnostic> {
    let verify_only = matches!(inspection, Inspection::VerifyOnly);
    let tag = item.tag.as_str();
    let state = |exists: bool| {
        if !exists && verify_only {
            State::Blocked
        } else {
            State::from_done(exists)
        }
    };
    let registry = (!item.attachments.is_empty())
        .then(|| client.package_registry())
        .flatten();
    let local_input = |name: &str| {
        if verify_only {
            return Ok(None);
        }
        let dir = if matches!(inspection, Inspection::GitLabWrite(_)) {
            verification::input_dir(repo)
        } else {
            PathBuf::from(verification::setting("BUMPTHIS_ARTIFACT_DIR")?)
        };
        verification::regular_input(&dir, name).map(Some)
    };
    let readback = repo.path().join(".git/bumpthis-preview-attachment");
    let inspect_tag = |plan: &mut Plan| {
        let tag_action = format!("Annotated tag {tag} at {target}");
        let tagged = if client.bitbucket_cloud().is_some() {
            repo.inspect_annotated_tag(&item.tag)
        } else {
            client.inspect_tag(&item.tag, &repo.commit)
        };
        match &tagged {
            Ok(tagged) => plan.add(state(*tagged), tag_action),
            Err(err) => plan.add(State::Blocked, format!("{tag_action}: {err}")),
        }
        if policy.sign_tags {
            match verification::setting("BUMPTHIS_OPENPGP_FINGERPRINT") {
                Ok(key)
                    if matches!(key.len(), 40 | 64)
                        && key.bytes().all(|b| b.is_ascii_hexdigit()) =>
                {
                    match repo.check_signature_present(&item.tag) {
                        Ok(()) => {
                            plan.add(State::NotVerifiable, format!("OpenPGP signature for {tag}"))
                        }
                        Err(err) => plan.add(State::Blocked, format!("{tag}: {err}")),
                    }
                }
                _ => plan.add(
                    State::Blocked,
                    "Set BUMPTHIS_OPENPGP_FINGERPRINT to a full fingerprint",
                ),
            }
        }
        matches!(tagged, Ok(false))
    };
    if let Some(cloud) = client.bitbucket_cloud() {
        let tagged = repo.inspect_annotated_tag(&item.tag).map_err(forge_error)?;
        for name in &item.attachments {
            let action = format!(
                "Stage repository download {}",
                cloud.download_url(&item.tag, name)
            );
            match local_input(name).and_then(|local| {
                cloud
                    .reconcile_download(&item.tag, name, local.as_deref(), &readback, false)
                    .map_err(forge_error)
            }) {
                Ok(false) if tagged => plan.add(State::Blocked, action),
                Ok(exists) => plan.add(state(exists), action),
                Err(err) => plan.add(State::Blocked, format!("{action}: {}", err.message)),
            }
        }
        return Ok(Some(PublicRelease {
            pending: inspect_tag(plan),
            missing_link: false,
        }));
    }
    let signed_push = policy.sign_tags && inspect_tag(plan);
    let mut upload = false;
    if let Some(registry) = registry {
        for name in &item.attachments {
            let action = format!("Stage generic package attachment {name} for {tag}");
            match local_input(name).and_then(|local| {
                registry
                    .inspect_attachment(&item.tag, name, local.as_deref(), &readback)
                    .map_err(forge_error)
            }) {
                Ok(exists) => {
                    upload |= !exists;
                    plan.add(state(exists), action);
                }
                Err(err) => plan.add(State::Blocked, format!("{action}: {}", err.message)),
            }
        }
    }
    let create_tag = !policy.sign_tags && inspect_tag(plan);
    let prerelease = item.section.version.candidate_base().is_some();
    let artifacts = policy.artifacts.get(&item.name);
    if !item.draft && artifacts.is_none() && (item.attachments.is_empty() || registry.is_some()) {
        let record = client
            .inspect_release(&item.tag, &repo.commit, item.text(), prerelease)
            .map_err(forge_error)?;
        let mut action = format!("Forge release {tag}: {}", item.title);
        if registry.is_some() {
            action.push_str(&format!(
                " with attachment links for {}",
                item.attachments.join(", ")
            ));
        }
        plan.add(state(record.is_some()), action);
        if !verify_only && let Some(gitlab) = client.package_registry() {
            let move_alias = if let Some(alias) = &item.major_tag {
                repo.tag_object(alias).map_err(forge_error)?.as_deref()
                    != Some(repo.commit.as_str())
            } else {
                false
            };
            let mode = if record.is_some() {
                PublicationMode::VerifyOnly
            } else if create_tag {
                PublicationMode::Publish
            } else {
                PublicationMode::PublishTagged
            };
            if record.is_some() && (signed_push || create_tag) {
                return Err(super::invalid("Published GitLab release tag is missing"));
            }
            gitlab
                .require_release_writes(mode, signed_push || move_alias, upload)
                .map_err(forge_error)?;
            if let Inspection::GitLabWrite(action) = inspection {
                *action = if signed_push {
                    PublicationMode::Publish
                } else {
                    mode
                };
            }
        }
        return Ok(Some(PublicRelease {
            pending: record.is_none(),
            missing_link: record
                .is_some_and(|r| super::comments::usable_link(r.notes_url.as_deref()).is_none()),
        }));
    }
    Plan::capabilities(
        client,
        &[bumpthis_forge::Capability::DraftAssets],
        Some(plan),
    )?;
    let drafts = client.drafts().map_err(forge_error)?;
    let record = drafts.lookup(&item.tag).map_err(forge_error)?;
    let stage = format!("Stage forge release {tag}");
    if let Some(record) = &record
        && let Err(err) = record.validate(
            &item.tag,
            &repo.commit,
            item.text(),
            prerelease,
            verify_only,
        )
    {
        plan.add(State::Blocked, format!("{stage}: {err}"));
    } else {
        plan.add(state(record.is_some()), stage);
    }
    for name in &item.attachments {
        let action = format!("Attachment {name} on {tag}");
        let inspect = || -> Result<State, Diagnostic> {
            let local = local_input(name)?;
            if let Some(record) = &record {
                if drafts
                    .download(record, name, &readback)
                    .map_err(forge_error)?
                {
                    if let Some(local) = local
                        && bumpthis_forge::artifact_sha256(&local).map_err(forge_error)?
                            != bumpthis_forge::artifact_sha256(&readback).map_err(forge_error)?
                    {
                        return Err(super::invalid(format!(
                            "Release asset '{name}' has a conflicting digest."
                        )));
                    }
                    return Ok(State::Done);
                }
                if !record.draft {
                    return Ok(State::Blocked);
                }
            }
            Ok(state(false))
        };
        match inspect() {
            Ok(status) => plan.add(status, action),
            Err(err) => plan.add(State::Blocked, format!("{action}: {}", err.message)),
        }
    }
    if let Some(names) = artifacts {
        let mut dir = None;
        for key in [
            "BUMPTHIS_ARTIFACT_DIR",
            "BUMPTHIS_BUILDER_ID",
            "BUMPTHIS_SIGSTORE_ISSUER",
            "BUMPTHIS_SIGSTORE_IDENTITY",
        ] {
            if verify_only && key == "BUMPTHIS_ARTIFACT_DIR" {
                continue;
            }
            match verification::setting(key) {
                Ok(value) if key == "BUMPTHIS_ARTIFACT_DIR" => dir = Some(PathBuf::from(value)),
                Ok(_) => (),
                Err(err) => plan.add(State::Blocked, err.message),
            }
        }
        for name in names {
            if let Some(dir) = &dir
                && let Err(err) = verification::check_local_inputs(dir, name)
            {
                plan.add(State::Blocked, format!("{name}: {}", err.message));
            }
            for suffix in ["", ".spdx.json", ".intoto.json", ".sigstore.json"] {
                let asset = format!("{name}{suffix}");
                let exists = match &record {
                    Some(r) => drafts.has_asset(r, &asset).map_err(forge_error)?,
                    None => false,
                };
                let status = if !exists && record.as_ref().is_some_and(|r| !r.draft) {
                    State::Blocked
                } else {
                    state(exists)
                };
                plan.add(status, format!("Attachment {asset} on {tag}"));
            }
            plan.add(
                State::NotVerifiable,
                format!("Verify {name} and its signed provenance"),
            );
        }
    }
    let public = record.as_ref().is_some_and(|r| !r.draft);
    let keep_draft = item.draft && !public;
    plan.add(
        state(if keep_draft { record.is_some() } else { public }),
        format!(
            "{} {tag}",
            if keep_draft {
                "Keep draft"
            } else {
                "Publish forge release"
            }
        ),
    );
    Ok((!keep_draft).then(|| PublicRelease {
        pending: !public,
        missing_link: record
            .is_some_and(|r| super::comments::usable_link(r.html_url.as_deref()).is_none()),
    }))
}
