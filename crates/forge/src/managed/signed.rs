//! GitHub signs the commit object. The managed ref still moves only under its Git lease.
use super::{GitRemote, ReleaseSnapshot, checked, edited_tree, git, managed_message, write_object};
use crate::{AppIdentity, Error, ObjectId, http::Rest};
use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize)]
struct GitObject {
    sha: String,
}

#[derive(Deserialize)]
struct Identity {
    email: String,
}

#[derive(Deserialize)]
struct Verification {
    verified: bool,
    reason: String,
    signature: Option<String>,
    payload: Option<String>,
}

#[derive(Deserialize)]
struct Commit {
    sha: String,
    author: Identity,
    committer: Identity,
    verification: Verification,
}

impl Commit {
    fn verified(&self, signer: &AppIdentity) -> bool {
        self.verification.verified
            && self.verification.reason == "valid"
            && self.author.email == signer.email()
            && self.committer.email == "noreply@github.com"
    }

    /// Import the signed object without creating an intermediate remote ref. Only
    /// the exact GitHub object ID is eligible for the subsequent compare-and-swap.
    fn import(&self, dir: &Path, signer: &AppIdentity) -> Result<ObjectId, Error> {
        if !self.verified(signer) {
            return Err(Error::Invalid(
                "Expected a GitHub-verified signature for the selected app",
            ));
        }
        let id = ObjectId::new(&self.sha)?;
        let signature = self
            .verification
            .signature
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or(Error::InvalidResponse)?;
        let (headers, message) = self
            .verification
            .payload
            .as_deref()
            .and_then(|s| s.split_once("\n\n"))
            .ok_or(Error::InvalidResponse)?;
        let folded = signature.replace('\n', "\n ");
        let raw = format!("{headers}\ngpgsig {folded}\n\n{message}");
        if write_object(dir, "commit", &raw)? == id {
            return Ok(id);
        }
        Err(Error::Invalid(
            "GitHub signature payload differs from the returned commit",
        ))
    }
}

pub(super) fn verified_head(
    api: &Rest,
    signer: &AppIdentity,
    head: &ObjectId,
) -> Result<bool, Error> {
    let commit: Commit = api.request("GET", &format!("/git/commits/{}", head.as_str()), None)?;
    Ok(commit.sha == head.as_str() && commit.verified(signer))
}

impl GitRemote<'_> {
    /// Build a managed commit in the signing mode selected for this remote.
    pub fn prepare_commit(
        &self,
        snapshot: &ReleaseSnapshot,
        edits: &BTreeMap<String, String>,
        promotion: Option<u64>,
    ) -> Result<ObjectId, Error> {
        self.prepare_commit_with_signoff(snapshot, edits, promotion, None)
    }

    pub fn prepare_commit_with_signoff(
        &self,
        snapshot: &ReleaseSnapshot,
        edits: &BTreeMap<String, String>,
        promotion: Option<u64>,
        signoff: Option<&str>,
    ) -> Result<ObjectId, Error> {
        self.prepare_with_instructions(
            snapshot,
            &super::write_edits(edits),
            promotion,
            signoff,
            &super::Instructions::default(),
        )
    }

    pub fn prepare_with_instructions(
        &self,
        snapshot: &ReleaseSnapshot,
        edits: &super::ReleaseEdits,
        promotion: Option<u64>,
        signoff: Option<&str>,
        instructions: &super::Instructions,
    ) -> Result<ObjectId, Error> {
        if signoff
            .is_some_and(|identity| identity.is_empty() || identity.contains(char::is_control))
        {
            return Err(Error::Invalid("Expected a single-line signoff identity"));
        }
        let dir = snapshot.path();
        let parent = snapshot.target.as_str();
        let tree = edited_tree(dir, &snapshot.target, edits)?;
        let Some((api, signer)) = self.signing else {
            return super::managed_commit(
                dir,
                &snapshot.base,
                tree.as_str(),
                parent,
                promotion,
                signoff,
                instructions,
            );
        };
        let message = managed_message(
            &snapshot.base,
            tree.as_str(),
            promotion,
            signoff,
            instructions,
        );
        let expected = format!("{} {parent}\n{message}", tree.as_str());
        let matches_plan = |oid: &ObjectId| -> Result<bool, Error> {
            let info = checked(git(dir).args(["show", "-s", "--format=%T %P%n%B", oid.as_str()]))?;
            Ok(info.trim_end_matches('\n') == expected)
        };
        // capture already authenticated the previous head. Reuse it even though
        // asking GitHub to sign the same plan again could yield a new timestamp.
        if let Some(head) = &snapshot.previous
            && matches_plan(head)?
        {
            return Ok(head.clone());
        }
        let base_tree = checked(git(dir).args(["rev-parse", &format!("{parent}^{{tree}}")]))?;
        let mut entries = Vec::new();
        for (path, content) in edits {
            let entry = checked(git(dir).args([
                "--literal-pathspecs",
                "ls-tree",
                if content.is_some() {
                    tree.as_str()
                } else {
                    parent
                },
                "--",
                path,
            ]))?;
            let mode = entry
                .split_whitespace()
                .next()
                .ok_or(Error::InvalidResponse)?;
            entries.push(match content {
                Some(text) => json!({"path": path, "mode": mode, "type": "blob", "content": text}),
                None => json!({"path": path, "mode": mode, "type": "blob", "sha": null}),
            });
        }
        let created: GitObject = api.request(
            "POST",
            "/git/trees",
            Some(&json!({"base_tree": base_tree.trim_end(), "tree": entries})),
        )?;
        if created.sha != tree.as_str() {
            return Err(Error::Invalid(
                "GitHub tree differs from the prepared release",
            ));
        }
        // Omitting author, committer and signature lets GitHub sign for the installation.
        let commit: Commit = api.request(
            "POST",
            "/git/commits",
            Some(&json!({"tree": tree.as_str(), "parents": [parent], "message": message})),
        )?;
        let oid = commit.import(dir, signer)?;
        if !matches_plan(&oid)? {
            return Err(Error::Invalid(
                "GitHub commit differs from the prepared release",
            ));
        }
        Ok(oid)
    }
}
