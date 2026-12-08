//! Create and verify annotated release tags, with optional OpenPGP signing.
use super::{GitRemote, IntegratedRelease, checked, git};
use crate::{Error, ObjectId, Tag};
use std::{env, path::Path, process::Command};

fn openpgp(dir: &Path) -> Command {
    let mut cmd = git(dir);
    // Keep Git isolated from caller configuration. Only GnuPG needs the keyring.
    if let Some(home) = env::var_os("GNUPGHOME") {
        cmd.env("GNUPGHOME", home);
    } else if let Some(home) = env::var_os("HOME") {
        cmd.env("GNUPGHOME", Path::new(&home).join(".gnupg"));
    }
    cmd.args(["-c", "gpg.format=openpgp", "-c", "gpg.program=gpg"]);
    cmd
}

fn verify(
    repo: &IntegratedRelease,
    tag: &Tag,
    object: &ObjectId,
    key: Option<&str>,
) -> Result<(), Error> {
    let dir = repo.path();
    let header = checked(git(dir).args(["cat-file", "tag", object.as_str()]))?;
    if !header.starts_with(&format!(
        "object {}\ntype commit\ntag {}\n",
        repo.commit.as_str(),
        tag.as_str()
    )) {
        return Err(Error::Invalid("Tag name or release commit differs"));
    }
    let Some(key) = key else {
        return Ok(());
    };
    let mut command = openpgp(dir);
    // Git writes the detached signature under TMPDIR; its /tmp fallback is absent on Windows.
    #[cfg(windows)]
    command.env("TMPDIR", dir);
    let out = command
        .args(["verify-tag", "--raw", object.as_str()])
        .output()
        .map_err(|_| Error::Transport)?;
    let status = String::from_utf8_lossy(&out.stderr);
    let valid = status
        .lines()
        .filter_map(|line| line.strip_prefix("[GNUPG:] VALIDSIG "))
        .any(|sig| {
            let mut fields = sig.split_ascii_whitespace();
            fields.next().is_some_and(|f| f.eq_ignore_ascii_case(key))
                || fields.nth(8).is_some_and(|f| f.eq_ignore_ascii_case(key))
        });
    if out.status.success()
        && valid
        && !status.lines().any(|line| {
            ["EXPKEYSIG", "EXPSIG", "REVKEYSIG", "BADSIG"]
                .iter()
                .any(|bad| line.starts_with(&format!("[GNUPG:] {bad} ")))
        })
    {
        Ok(())
    } else {
        Err(Error::Invalid(
            "Release tag signature does not verify with the configured fingerprint",
        ))
    }
}

impl IntegratedRelease {
    /// Check the fetched annotated tag's name and target without running a signer.
    pub fn inspect_annotated_tag(&self, tag: &Tag) -> Result<bool, Error> {
        let Some(object) = self.tag_object(tag)? else {
            return Ok(false);
        };
        verify(self, tag, &ObjectId::new(&object)?, None)?;
        Ok(true)
    }

    /// Inspect the fetched tag without invoking the signature verifier.
    pub fn check_signature_present(&self, tag: &Tag) -> Result<(), Error> {
        if let Some(object) = self.tag_object(tag)? {
            let text = checked(git(self.path()).args(["cat-file", "tag", &object]))?;
            if !text.contains("\n-----BEGIN PGP SIGNATURE-----\n")
                || !text.trim_end().ends_with("-----END PGP SIGNATURE-----")
            {
                return Err(Error::Invalid(
                    "Existing release tag has no OpenPGP signature",
                ));
            }
        }
        Ok(())
    }

    pub fn tag_object(&self, tag: &Tag) -> Result<Option<String>, Error> {
        let dir = self.path();
        let name = format!("refs/tags/{}", tag.as_str());
        let refs =
            checked(git(dir).args(["for-each-ref", "--format=%(refname) %(objectname)", &name]))?;
        Ok(refs
            .lines()
            .filter_map(|row| row.split_once(' '))
            .find(|(r, _)| *r == name)
            .map(|(_, oid)| oid.to_owned()))
    }
}

impl GitRemote<'_> {
    /// Advance the alias under a lease against the fetched tag snapshot.
    pub fn move_major_tag(&self, repo: &IntegratedRelease, tag: &Tag) -> Result<(), Error> {
        let dir = repo.path();
        let name = format!("refs/tags/{}", tag.as_str());
        let previous = repo.tag_object(tag)?;
        if previous.as_deref() == Some(repo.commit.as_str()) {
            return Ok(());
        }
        let lease = format!(
            "--force-with-lease={name}:{}",
            previous.as_deref().unwrap_or("")
        );
        let spec = format!("{}:{name}", repo.commit.as_str());
        checked(self.git(dir).args(["push", &lease, &self.url, &spec])).map(|_| ())
    }

    pub fn signed_tag(
        &self,
        repo: &IntegratedRelease,
        tag: &Tag,
        key: &str,
        create: bool,
    ) -> Result<(), Error> {
        self.annotated_tag(repo, tag, Some(key), create).map(|_| ())
    }

    /// Return true only when this push created the verified remote tag.
    pub fn annotated_tag(
        &self,
        repo: &IntegratedRelease,
        tag: &Tag,
        key: Option<&str>,
        create: bool,
    ) -> Result<bool, Error> {
        if key.is_some_and(|key| {
            !matches!(key.len(), 40 | 64) || !key.bytes().all(|b| b.is_ascii_hexdigit())
        }) {
            return Err(Error::Invalid(
                "Set BUMPTHIS_OPENPGP_FINGERPRINT to a full OpenPGP fingerprint",
            ));
        }
        let dir = repo.path();
        let name = format!("refs/tags/{}", tag.as_str());
        let lookup = || {
            let listing = checked(
                self.git(dir)
                    .args(["ls-remote", "--refs", &self.url, &name]),
            )?;
            if listing.is_empty() {
                return Ok(None);
            }
            let (id, found) = listing
                .trim_end()
                .split_once('\t')
                .ok_or(Error::InvalidResponse)?;
            if found != name {
                return Err(Error::InvalidResponse);
            }
            ObjectId::new(id).map(Some)
        };
        let mut created = false;
        let mut object = lookup()?;
        if object.is_none() && create {
            let mut command = openpgp(dir);
            command.arg("tag");
            if let Some(key) = key {
                command.args(["-s", "-u", key]);
            } else {
                command.arg("-a");
            }
            checked(command.args(["-m", tag.as_str(), "--", tag.as_str(), repo.commit.as_str()]))?;
            let local = checked(git(dir).args(["rev-parse", &name]))?;
            let local = ObjectId::new(local.trim_end())?;
            verify(repo, tag, &local, key)?;
            // No force. A racing publisher's object must pass the same checks.
            let pushed = checked(self.git(dir).args([
                "push",
                "--porcelain",
                &self.url,
                &format!("{}:{name}", local.as_str()),
            ]));
            created = pushed
                .as_ref()
                .is_ok_and(|out| out.lines().any(|line| line.starts_with("*\t")));
            object = lookup()?;
            if object.is_none() {
                pushed?;
            }
        }
        let object = object.ok_or(Error::Invalid("Required annotated tag is missing"))?;
        checked(self.git(dir).args([
            "fetch",
            "--no-tags",
            "--no-recurse-submodules",
            &self.url,
            &name,
        ]))?;
        verify(repo, tag, &object, key)?;
        if lookup()?.as_ref() != Some(&object) {
            return Err(Error::Invalid("Tag changed during verification"));
        }
        Ok(created)
    }
}
