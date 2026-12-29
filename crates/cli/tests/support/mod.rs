use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

#[cfg(unix)]
#[allow(dead_code)]
pub mod executable;

pub struct Repo(pub PathBuf, pub std::sync::OnceLock<std::process::Child>);

impl Repo {
    pub fn new() -> Self {
        Self::init(&[])
    }

    pub fn init(options: &[&str]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "bumpthis-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let repo = Self(path, Default::default());
        let mut args = vec!["init", "-q", "--template="];
        args.extend_from_slice(options);
        repo.git(&args);
        // Git for Windows converts line endings by default, but the tests compare exact bytes.
        // These small repositories never need automatic maintenance, so skip its process per commit.
        fs::OpenOptions::new()
            .append(true)
            .open(repo.0.join(".git/config"))
            .unwrap()
            .write_all(b"\n[core]\n\tautocrlf = false\n[maintenance]\n\tauto = false\n")
            .unwrap();
        repo
    }

    pub fn git(&self, args: &[&str]) -> String {
        self.git_with_env(args, &[])
    }

    pub fn git_with_env(&self, args: &[&str], vars: &[(&str, &str)]) -> String {
        let out = Command::new("git")
            .envs(vars.iter().copied())
            .current_dir(&self.0)
            .env("GIT_CONFIG_GLOBAL", self.0.join("empty.gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=Tester",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
    }

    pub fn commit(&self, message: &str) {
        self.git(&["commit", "-qm", message, "--allow-empty"]);
    }

    pub fn run(&self, command: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&self.0)
            .arg(command)
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        if let Some(worker) = self.1.get_mut() {
            let _ = worker.kill();
            let _ = worker.wait();
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}
