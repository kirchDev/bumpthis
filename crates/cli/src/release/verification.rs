use super::Publication;
use crate::release_pr::forge_error;
use bumpthis_config::Verification;
use bumpthis_core::Diagnostic;
use bumpthis_forge::{
    Capability, ConfirmedRelease, DraftRelease, Drafts, IntegratedRelease, PublicationMode,
    ReleasePulls,
};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn error(message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(
        "release.verification",
        message,
        "Check the configured artifact inputs, signing identity and verification tools.",
    )
}

pub(super) fn setting(name: &str) -> Result<String, Diagnostic> {
    env::var(name)
        .ok()
        .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
        .ok_or_else(|| error(format!("Set {name} for release verification.")))
}

pub(super) fn input_dir(repo: &IntegratedRelease) -> PathBuf {
    repo.path().join(".git/bumpthis-inputs")
}

pub(super) fn input_names(
    releases: &[Publication],
    policy: &Verification,
) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    for release in releases {
        names.extend(release.attachments.iter().cloned());
        for name in policy.artifacts.get(&release.name).into_iter().flatten() {
            names.insert(name.clone());
            names.insert(format!("{name}.spdx.json"));
        }
    }
    names
}

pub(super) fn snapshot_inputs(
    repo: &IntegratedRelease,
    releases: &[Publication],
    policy: &Verification,
) -> Result<(), Diagnostic> {
    let names = input_names(releases, policy);
    if names.is_empty() {
        return Ok(());
    }
    let source = PathBuf::from(setting("BUMPTHIS_ARTIFACT_DIR")?);
    let dest = input_dir(repo);
    fs::create_dir_all(&dest).map_err(|_| error("Cannot prepare artifact input directory."))?;
    for name in names {
        let path = source.join(&name);
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            return Err(error(format!("Expected regular artifact input '{name}'.")));
        }
        fs::copy(path, dest.join(&name))
            .map_err(|_| error(format!("Cannot snapshot '{name}'.")))?;
    }
    Ok(())
}

pub(super) fn reconcile(
    client: &dyn ReleasePulls,
    repo: &IntegratedRelease,
    publication: &Publication,
    policy: &Verification,
    mut mode: PublicationMode,
) -> Result<ConfirmedRelease, Diagnostic> {
    let tag = &publication.tag;
    let section = &publication.section;
    let prerelease = section.version.candidate_base().is_some();
    let artifacts = policy.artifacts.get(&publication.name);
    let registry = (!publication.attachments.is_empty())
        .then(|| client.package_registry())
        .flatten();
    let drafts = (publication.draft
        || artifacts.is_some()
        || (!publication.attachments.is_empty()
            && registry.is_none()
            && client.bitbucket_cloud().is_none()))
    .then(|| client.drafts())
    .transpose()
    .map_err(forge_error)?;
    let key = policy
        .sign_tags
        .then(|| setting("BUMPTHIS_OPENPGP_FINGERPRINT"))
        .transpose()?;
    if let Some(cloud) = client.bitbucket_cloud() {
        let mut attachment_urls = Vec::new();
        if !publication.attachments.is_empty() {
            let tagged = repo.inspect_annotated_tag(tag).map_err(forge_error)?;
            let inputs = (mode == PublicationMode::Publish).then(|| input_dir(repo));
            let readback = repo.path().join(".git/download-readback");
            for name in &publication.attachments {
                let local = inputs.as_ref().map(|dir| dir.join(name));
                if !cloud
                    .reconcile_download(
                        tag,
                        name,
                        local.as_deref(),
                        &readback,
                        inputs.is_some() && !tagged,
                    )
                    .map_err(forge_error)?
                {
                    return Err(error(format!("Bitbucket download '{name}' is missing.")));
                }
                attachment_urls.push(cloud.download_url(tag, name));
            }
        }
        let created = client
            .git_remote()
            .map_err(forge_error)?
            .annotated_tag(repo, tag, key.as_deref(), mode == PublicationMode::Publish)
            .map_err(forge_error)?;
        return Ok(ConfirmedRelease {
            draft: false,
            attachment_urls,
            notes_url: Some(cloud.changelog_url(&repo.commit, &section.path)),
            created,
        });
    }
    let verify_tag = |create| {
        if let Some(key) = &key {
            client
                .git_remote()
                .map_err(forge_error)?
                .signed_tag(repo, tag, key, create)
                .map_err(forge_error)?;
        }
        Ok::<(), Diagnostic>(())
    };
    if key.is_some() {
        let create = mode == PublicationMode::Publish;
        if create && client.package_registry().is_none() {
            client
                .require(&[Capability::ReleaseCreate])
                .map_err(forge_error)?;
        }
        verify_tag(create)?;
        if create {
            mode = PublicationMode::PublishTagged;
        }
    }
    let Some(drafts) = drafts else {
        let record = if let Some(registry) = registry {
            let inputs = (mode != PublicationMode::VerifyOnly).then(|| input_dir(repo));
            registry.publish_attachments(
                tag,
                repo,
                publication.text(),
                mode,
                &publication.attachments,
                inputs.as_deref(),
            )
        } else {
            client.reconcile_version(tag, &repo.commit, publication.text(), prerelease, mode)
        }
        .map_err(forge_error)?;
        if key.is_some() && mode == PublicationMode::PublishTagged {
            verify_tag(false)?;
        }
        return Ok(record);
    };
    let release = drafts
        .stage(tag, &repo.commit, publication.text(), prerelease, mode)
        .map_err(forge_error)?;
    let work = repo.path().join(".git/bumpthis-evidence");
    fs::create_dir_all(&work).map_err(|_| error("Cannot prepare private evidence directory."))?;
    let inputs = (mode != PublicationMode::VerifyOnly).then(|| input_dir(repo));
    let evidence = Evidence {
        drafts,
        release,
        work,
    };
    for name in &publication.attachments {
        if let Some(dir) = &inputs {
            evidence.persist(name, &dir.join(name))?;
        } else if !evidence.download(name, &evidence.work.join("readback"))? {
            return Err(error(format!("Release asset '{name}' is missing.")));
        }
    }
    if let Some(names) = artifacts {
        let signer = Signer {
            builder: setting("BUMPTHIS_BUILDER_ID")?,
            issuer: setting("BUMPTHIS_SIGSTORE_ISSUER")?,
            identity: setting("BUMPTHIS_SIGSTORE_IDENTITY")?,
        };
        for name in names {
            evidence.verify_artifact(
                name,
                repo.commit.as_str(),
                tag.as_str(),
                inputs.as_deref(),
                &signer,
            )?;
        }
    }
    verify_tag(false)?;
    evidence
        .drafts
        .finish_with_visibility(
            &evidence.release,
            tag,
            &repo.commit,
            publication.draft,
            publication.latest,
        )
        .map_err(forge_error)
}

struct Evidence<'a> {
    drafts: Drafts<'a>,
    release: DraftRelease,
    work: PathBuf,
}

struct Signer {
    builder: String,
    issuer: String,
    identity: String,
}

fn sha256(path: &Path) -> Result<String, Diagnostic> {
    bumpthis_forge::artifact_sha256(path).map_err(forge_error)
}

fn check_spdx(path: &Path, digest: &str) -> Result<(), Diagnostic> {
    let doc: Value = fs::File::open(path)
        .ok()
        .and_then(|f| serde_json::from_reader(f).ok())
        .ok_or_else(|| error("Expected an SPDX JSON SBOM."))?;
    let has_subject = ["files", "packages"]
        .iter()
        .filter_map(|key| doc[key].as_array())
        .flatten()
        .filter_map(|entry| entry["checksums"].as_array())
        .flatten()
        .any(|c| {
            c["algorithm"] == "SHA256"
                && c["checksumValue"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(digest))
        });
    if !matches!(doc["spdxVersion"].as_str(), Some("SPDX-2.2" | "SPDX-2.3"))
        || doc["SPDXID"] != "SPDXRef-DOCUMENT"
        || doc["dataLicense"] != "CC0-1.0"
        || doc["name"].as_str().is_none_or(str::is_empty)
        || doc["documentNamespace"].as_str().is_none_or(str::is_empty)
        || doc["creationInfo"]["created"]
            .as_str()
            .is_none_or(str::is_empty)
        || doc["creationInfo"]["creators"]
            .as_array()
            .is_none_or(Vec::is_empty)
        || !has_subject
    {
        return Err(error(
            "Expected an SPDX 2.2 or 2.3 document containing the artifact SHA-256.",
        ));
    }
    Ok(())
}

pub(super) fn regular_input(dir: &Path, name: &str) -> Result<PathBuf, Diagnostic> {
    let path = dir.join(name);
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return Err(error(format!("Expected regular artifact input '{name}'.")));
    }
    fs::File::open(&path).map_err(|_| error(format!("Cannot read artifact input '{name}'.")))?;
    Ok(path)
}

pub(super) fn check_local_inputs(dir: &Path, name: &str) -> Result<(), Diagnostic> {
    let artifact = regular_input(dir, name)?;
    let sbom = regular_input(dir, &format!("{name}.spdx.json"))?;
    check_spdx(&sbom, &sha256(&artifact)?)
}

impl Evidence<'_> {
    fn download(&self, name: &str, path: &Path) -> Result<bool, Diagnostic> {
        self.drafts
            .download(&self.release, name, path)
            .map_err(forge_error)
    }

    fn upload_and_read(&self, name: &str, src: &Path, dest: &Path) -> Result<(), Diagnostic> {
        self.drafts
            .upload(&self.release, name, src)
            .map_err(forge_error)?;
        for delay in [0, 1, 2, 4] {
            std::thread::sleep(std::time::Duration::from_secs(delay));
            if self.download(name, dest)? {
                return Ok(());
            }
        }
        Err(error(format!("Uploaded asset '{name}' is missing.")))
    }

    /// Check the persisted bytes even after a conflict or a lost upload response.
    fn persist(&self, name: &str, local: &Path) -> Result<(), Diagnostic> {
        let readback = self.work.join("readback");
        if !self.download(name, &readback)? {
            self.upload_and_read(name, local, &readback)?;
        }
        if sha256(local)? != sha256(&readback)? {
            return Err(error(format!(
                "Release asset '{name}' has a conflicting digest."
            )));
        }
        Ok(())
    }

    fn input(&self, name: &str, dest: &Path, dir: Option<&Path>) -> Result<(), Diagnostic> {
        if let Some(dir) = dir {
            let src = regular_input(dir, name)?;
            fs::copy(src, dest).map_err(|_| error(format!("Cannot snapshot '{name}'.")))?;
        } else if !self.download(name, dest)? {
            return Err(error(format!("Release asset '{name}' is missing.")));
        }
        Ok(())
    }
}

impl Signer {
    fn cosign(&self, sign: bool, bundle: &Path, statement: &Path) -> Result<(), Diagnostic> {
        let mut cmd = Command::new("cosign");
        if sign {
            cmd.args(["sign-blob", "--yes"]);
        } else {
            cmd.args([
                "verify-blob",
                "--certificate-identity",
                &self.identity,
                "--certificate-oidc-issuer",
                &self.issuer,
            ]);
        }
        let status = cmd
            .arg("--bundle")
            .arg(bundle)
            .arg(statement)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status()
            .map_err(|_| error("Cannot execute cosign."))?;
        if !status.success() {
            return Err(error(
                "Sigstore provenance signing or identity verification failed.",
            ));
        }
        Ok(())
    }
}

impl Evidence<'_> {
    fn verify_artifact(
        &self,
        name: &str,
        commit: &str,
        tag: &str,
        inputs: Option<&Path>,
        signer: &Signer,
    ) -> Result<(), Diagnostic> {
        let artifact = self.work.join("subject");
        let sbom = self.work.join("sbom");
        let statement = self.work.join("statement");
        let bundle = self.work.join("bundle");
        let sbom_name = format!("{name}.spdx.json");
        let statement_name = format!("{name}.intoto.json");
        let bundle_name = format!("{name}.sigstore.json");
        self.input(name, &artifact, inputs)?;
        self.input(&sbom_name, &sbom, inputs)?;
        let digest = sha256(&artifact)?;
        check_spdx(&sbom, &digest)?;
        let provenance = json!({
            "_type":"https://in-toto.io/Statement/v1","predicateType":"https://slsa.dev/provenance/v1",
            "subject":[{"name":name,"digest":{"sha256":digest}},{"name":sbom_name,"digest":{"sha256":sha256(&sbom)?}}],
            "predicate":{
                "buildDefinition":{"buildType":"https://github.com/kirchDev/bumpthis/releases/artifact/v1",
                    "externalParameters":{"tag":tag},"internalParameters":{},
                    "resolvedDependencies":[{"uri":self.drafts.source_uri(),"digest":{"gitCommit":commit}}]},
                "runDetails":{"builder":{"id":signer.builder}}
            }
        });
        fs::write(&statement, provenance.to_string())
            .map_err(|_| error("Cannot write provenance statement."))?;
        if inputs.is_some() {
            self.persist(name, &artifact)?;
            self.persist(&sbom_name, &sbom)?;
        }
        self.persist(&statement_name, &statement)?;
        if !self.download(&bundle_name, &bundle)? {
            if !self.release.draft {
                return Err(error("Published release lacks its Sigstore bundle."));
            }
            let generated = self.work.join("generated-bundle");
            signer.cosign(true, &generated, &statement)?;
            signer.cosign(false, &generated, &statement)?;
            self.upload_and_read(&bundle_name, &generated, &bundle)?;
        }
        signer.cosign(false, &bundle, &statement)
    }
}
