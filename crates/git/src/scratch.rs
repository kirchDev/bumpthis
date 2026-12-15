//! A temporary Git object database with read-only access to the source objects.
use super::{Error, GitOutput, capture, file_error, git, local_git, output_text};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) struct Scratch(PathBuf);

impl Scratch {
    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    pub(super) fn create() -> Result<Self, Error> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let temp = std::env::temp_dir();
        let temp = std::path::absolute(&temp)
            .map_err(|e| file_error(&temp, e, "Choose an accessible temporary directory."))?;
        loop {
            let path = temp.join(format!(
                "bumpthis-git-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut dir = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
            match dir.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(file_error(
                        &path,
                        e,
                        "Choose a writable temporary directory with enough free space.",
                    ));
                }
            }
        }
    }

    pub(super) fn command(&self) -> std::process::Command {
        let mut command = local_git();
        command
            .env("GIT_DIR", self.0.join("objects.git"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_ATTR_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=bumpthis",
                "-c",
                "user.email=bumpthis@localhost",
                "-c",
                "core.attributesFile=",
            ]);
        command
    }

    pub(super) fn git(&self, args: &[&str]) -> Result<GitOutput<'_>, Error> {
        capture(&self.0, self.command().args(args))
    }

    pub(super) fn for_repository(path: &Path) -> Result<Self, Error> {
        let scratch = Self::create()?;
        let format = output_text(git(path, &["rev-parse", "--show-object-format"])?)?;
        output_text(scratch.git(&[
            "init",
            "--bare",
            "--quiet",
            "--template=",
            &format!("--object-format={}", format.trim_end()),
        ])?)?;
        let objects = output_text(git(
            path,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "objects",
            ],
        )?)?;
        // Git's alternates file accepts C-quoted paths, including newlines.
        let mut alternate = String::from("\"");
        for byte in objects.strip_suffix('\n').unwrap_or(&objects).bytes() {
            use std::fmt::Write;
            write!(alternate, "\\{byte:03o}").unwrap();
        }
        alternate.push_str("\"\n");
        let alternates = scratch.0.join("objects.git/objects/info/alternates");
        fs::write(&alternates, alternate).map_err(|e| {
            file_error(
                &alternates,
                e,
                "Check free space and write access in the temporary directory.",
            )
        })?;
        let shallow = output_text(git(
            path,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "shallow",
            ],
        )?)?;
        match fs::copy(shallow.trim_end(), scratch.0.join("objects.git/shallow")) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(file_error(
                    Path::new(shallow.trim_end()),
                    e,
                    "Check that the shallow file is readable and the temporary directory is writable.",
                ));
            }
        }
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
