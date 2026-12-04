use crate::{Branch, Error, ObjectId, Token};
use std::{
    env, fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

pub(super) struct ScratchRepository(pub(super) PathBuf);

impl ScratchRepository {
    pub(super) fn create() -> Result<Self, Error> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let path = env::temp_dir().join(format!(
                "bumpthis-forge-push-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut dir = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
            match dir.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(Error::Transport),
            }
        }
    }

    fn git(
        &self,
        protocol: &str,
        token: &Token,
        username: &str,
        args: &[&str],
    ) -> Result<(), Error> {
        // The helper supplies the token on Git's credential pipe. The caller's
        // checkout, rewrite rules, credential helpers and hooks are never loaded.
        let mut cmd = Command::new("git");
        cmd.current_dir(&self.0)
            .env_clear()
            .env("PATH", env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", protocol)
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(["-c", "http.followRedirects=false"]);
        credentials(&mut cmd, token, username);
        let status = cmd
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|_| Error::Transport)?;
        if status.success() {
            Ok(())
        } else {
            Err(Error::Invalid("Git branch fast-forward failed"))
        }
    }
}

impl Drop for ScratchRepository {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn fast_forward(
    url: &str,
    branch: &Branch,
    target: &ObjectId,
    token: &Token,
    username: &str,
) -> Result<(), Error> {
    if username.is_empty() || username.chars().any(char::is_control) {
        return Err(Error::InvalidResponse);
    }
    transfer("https", url, branch, target, token, username)
}

fn transfer(
    protocol: &str,
    url: &str,
    branch: &Branch,
    target: &ObjectId,
    token: &Token,
    username: &str,
) -> Result<(), Error> {
    let scratch = ScratchRepository::create()?;
    let format = if target.as_str().len() == 64 {
        "--object-format=sha256"
    } else {
        "--object-format=sha1"
    };
    scratch.git(
        protocol,
        token,
        username,
        &["init", "--bare", "--template=", format],
    )?;
    scratch.git(
        protocol,
        token,
        username,
        &[
            "fetch",
            "--no-tags",
            "--no-recurse-submodules",
            url,
            target.as_str(),
        ],
    )?;
    let refspec = format!("{}:refs/heads/{}", target.as_str(), branch.as_str());
    scratch.git(
        protocol,
        token,
        username,
        &["push", "--porcelain", url, &refspec],
    )
}

pub(super) fn credentials(cmd: &mut Command, token: &Token, username: &str) {
    let helper = r#"!f() { if test "$1" = get; then printf '%s\n' "username=$BUMPTHIS_GIT_USERNAME" "password=$BUMPTHIS_GIT_PASSWORD"; fi; }; f"#;
    cmd.env("BUMPTHIS_GIT_USERNAME", username)
        .env("BUMPTHIS_GIT_PASSWORD", &token.secret)
        .args(["-c", &format!("credential.helper={helper}")]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_fast_forwards_and_preserves_a_diverged_remote_ref() {
        let remote = ScratchRepository::create().unwrap();
        let run = |args: &[&str]| -> String {
            let out = Command::new("git")
                .current_dir(&remote.0)
                .env_clear()
                .env("PATH", env::var_os("PATH").unwrap())
                .env("HOME", &remote.0)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(["-c", "user.name=test", "-c", "user.email=test@example.test"])
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap().trim().into()
        };
        run(&["init", "--bare", "--template="]);
        let tree = run(&["mktree"]);
        let root = run(&["commit-tree", &tree, "-m", "root"]);
        let next = run(&["commit-tree", &tree, "-p", &root, "-m", "next"]);
        let side = run(&["commit-tree", &tree, "-p", &root, "-m", "side"]);
        run(&["update-ref", "refs/heads/managed", &root]);
        run(&["update-ref", "refs/heads/main", &next]);
        run(&["update-ref", "refs/heads/side", &side]);
        let token = Token::new("forge.test", "test-token".into()).unwrap();
        for (target, ok) in [(&next, true), (&next, true), (&side, false), (&root, false)] {
            let result = transfer(
                "file",
                remote.0.to_str().unwrap(),
                &Branch::new("managed").unwrap(),
                &ObjectId::new(target).unwrap(),
                &token,
                "x-token-auth",
            );
            assert_eq!(result.is_ok(), ok);
            assert_eq!(run(&["rev-parse", "refs/heads/managed"]), next);
        }
    }
}
