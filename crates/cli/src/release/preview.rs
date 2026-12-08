use super::{Args, Publication, VerifiedRelease, notifications, verification};
use crate::{
    dry_run::{Plan, State},
    release_pr::forge_error,
};
use bumpthis_config::Verification;
use bumpthis_core::Diagnostic;
use bumpthis_forge::{Branch, IntegratedRelease, ReleasePulls};
use std::path::PathBuf;

pub(crate) fn preview(args: Args, plan: &mut Plan) -> Result<(), Diagnostic> {
    let base = Branch::new(&args.connection.target).map_err(forge_error)?;
    let client = args.connection.client().map_err(forge_error)?;
    let release = VerifiedRelease::load(
        client.as_ref(),
        &base,
        args.pr,
        args.promote,
        args.resend,
        Some(plan),
    )?;
    let resend = !release.resend.is_empty();
    for target in &release.resend {
        if !release.notifications.contains_key(target) {
            plan.add(
                State::Blocked,
                format!("Unknown notification target '{target}'"),
            );
        }
    }
    let mut last_public_pending = None;
    for item in &release.releases {
        let outcome = publication(
            client.as_ref(),
            &release.repo,
            item,
            &release.verification,
            resend,
            plan,
        );
        match outcome {
            Ok(Some(pending)) => last_public_pending = Some(pending),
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
    for (name, &service) in &release.notifications {
        if resend && !release.resend.contains(name) {
            continue;
        }
        if !last_public_pending.is_some_and(|pending| pending || resend) {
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
    if !resend {
        for package in &release.packages {
            package.preview(plan);
        }
        plan.add(State::NotVerifiable, "Forge write permissions");
    }
    Ok(())
}

pub(super) fn publication(
    client: &dyn ReleasePulls,
    repo: &IntegratedRelease,
    item: &Publication,
    policy: &Verification,
    verify_only: bool,
    plan: &mut Plan,
) -> Result<Option<bool>, Diagnostic> {
    let tag = item.tag.as_str();
    let state = |exists: bool| {
        if !exists && verify_only {
            State::Blocked
        } else {
            State::from_done(exists)
        }
    };
    let tag_action = format!("Annotated tag {tag} at {}", repo.commit.as_str());
    match client.inspect_tag(&item.tag, &repo.commit) {
        Ok(tagged) => plan.add(state(tagged), tag_action),
        Err(err) => plan.add(State::Blocked, format!("{tag_action}: {err}")),
    }
    if policy.sign_tags {
        match verification::setting("BUMPTHIS_OPENPGP_FINGERPRINT") {
            Ok(key)
                if matches!(key.len(), 40 | 64) && key.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                plan.add(State::NotVerifiable, format!("OpenPGP signature for {tag}"))
            }
            _ => plan.add(
                State::Blocked,
                "Set BUMPTHIS_OPENPGP_FINGERPRINT to a full fingerprint",
            ),
        }
    }
    let prerelease = item.section.version.candidate_base().is_some();
    let artifacts = policy.artifacts.get(&item.name);
    if !item.draft && artifacts.is_none() {
        let exists = client
            .inspect_release(&item.tag, &repo.commit, item.text(), prerelease)
            .map_err(forge_error)?;
        plan.add(
            state(exists),
            format!("Forge release {tag}: {}", item.title),
        );
        return Ok(Some(!exists));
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
            for suffix in ["", ".spdx.json", ".intoto.json", ".sigstore.json"] {
                let asset = format!("{name}{suffix}");
                if matches!(suffix, "" | ".spdx.json")
                    && let Some(dir) = &dir
                    && !dir
                        .join(&asset)
                        .symlink_metadata()
                        .is_ok_and(|m| m.is_file())
                {
                    plan.add(
                        State::Blocked,
                        format!("Missing regular artifact input {asset}"),
                    );
                }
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
    Ok((!keep_draft).then_some(!public))
}
