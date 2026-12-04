use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Repository(PathBuf);

impl Repository {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "bumpthis-offline-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let repo = Self(path);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "tag-template = 'release-{version}'\n",
        )
        .unwrap();
        for args in [
            &["init", "-q", "-b", "main", "--template="][..],
            &[
                "remote",
                "add",
                "origin",
                "https://example.invalid/offline.git",
            ],
            &["add", "bumpthis.toml"],
            &["commit", "-qm", "chore: configure tags"],
            &["tag", "release-1.2.3"],
            &["switch", "-qc", "fix-page"],
            &[
                "commit",
                "--allow-empty",
                "-qm",
                "fix: handle an empty page",
            ],
            &["switch", "-q", "main"],
            &["merge", "--no-ff", "-qm", "Merge fix-page", "fix-page"],
        ] {
            let output = Command::new("git")
                .env_clear()
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env(
                    "GIT_CONFIG_GLOBAL",
                    if cfg!(windows) { "NUL" } else { "/dev/null" },
                )
                .current_dir(&repo.0)
                .args([
                    "-c",
                    "user.name=Example",
                    "-c",
                    "user.email=test@example.invalid",
                ])
                .args(args)
                .output()
                .unwrap();
            assert_success(args, &output);
        }
        repo
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn assert_success(args: &[&str], output: &Output) {
    assert!(
        output.status.success(),
        "{args:?} exited {}\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_offline(directory: &Path, args: &[&str]) -> Output {
    let binary = env!("CARGO_BIN_EXE_bumpthis");
    // On Linux, reject socket creation in the CLI and all subprocesses. Keep the
    // trace so even a swallowed network error fails the contract.
    #[cfg(target_os = "linux")]
    let trace = directory.join("sockets.trace");
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut cmd = Command::new("strace");
        cmd.args([
            "-f",
            "-qq",
            "-e",
            "trace=socket",
            "-e",
            "inject=socket:error=EACCES",
            "-o",
        ])
        .arg(&trace)
        .args(["--", binary]);
        cmd
    };
    #[cfg(not(target_os = "linux"))]
    let mut command = Command::new(binary);

    let output = command
        .env_clear()
        .current_dir(directory)
        .args(args)
        .output()
        .unwrap();
    assert_success(args, &output);
    #[cfg(target_os = "linux")]
    {
        let sockets = fs::read_to_string(trace).unwrap();
        assert!(!sockets.contains("socket(AF_INET"), "{args:?}\n{sockets}");
    }
    output
}

#[test]
fn read_only_commands_work_in_a_local_checkout_without_credentials() {
    let repo = Repository::new();
    let help = run_offline(&repo.0, &["--help"]);
    let help = String::from_utf8(help.stdout).unwrap();
    for (args, expected) in [
        (&["next"][..], Some("1.2.4 (patch)")),
        (&["explain"], None),
        (&["changelog"], None),
        (&["lint", "fix: handle an empty page"], None),
    ] {
        // #9–#11 register these commands independently. Exercise each one as
        // soon as it ships. Already-landed commands are always required.
        if args[0] != "next"
            && !help
                .lines()
                .any(|line| line.split_whitespace().next() == Some(args[0]))
        {
            continue;
        }
        let output = run_offline(&repo.0, args);
        if let Some(expected) = expected {
            assert_eq!(
                String::from_utf8(output.stdout).unwrap().trim_end(),
                expected
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn repository_reads_respect_caller_trust_without_inheriting_credentials() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let repo = Repository::new();
    let bin = repo.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let git = bin.join("git");
    // Let real Git handle every operation. The probe fails even if the
    // credential is passed to just one of the merge-inspection subprocesses.
    fs::write(
        &git,
        r#"#!/bin/sh
: > "${0%/*}/called"
if [ -n "$GH_TOKEN" ]; then exit 99; fi
case "$(env) $*" in *config-secret-sentinel*) exit 99 ;; esac
if [ "$PWD" = "${0%/bin/git}" ]; then export GIT_TEST_ASSUME_DIFFERENT_OWNER=1; fi
PATH=${PATH#*:} exec git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let home = repo.0.join("home");
    fs::create_dir(&home).unwrap();
    // A checkout cannot grant itself trust.
    fs::OpenOptions::new()
        .append(true)
        .open(repo.0.join(".git/config"))
        .unwrap()
        .write_all(b"[safe]\n\tdirectory = *\n")
        .unwrap();
    let grant = format!("[safe]\n\tdirectory = {}\n", repo.0.display());
    let repo_path = repo.0.to_str().unwrap();
    // Git single-quotes fields in GIT_CONFIG_PARAMETERS.
    let quoted_path = repo_path.replace('\'', "'\\''");
    let legacy_grant = format!("'safe.directory={quoted_path}'");
    let command_grant = format!("'safe.directory'='{quoted_path}'");
    for (name, config, indexed, parameters, trusted) in [
        ("unlisted", "", None, "", false),
        ("listed", grant.as_str(), None, "", true),
        ("indexed grant", "", Some(repo_path), "", true),
        ("indexed reset", grant.as_str(), Some(""), "", false),
        ("command grant", "", None, command_grant.as_str(), true),
        (
            "legacy command grant",
            "",
            None,
            legacy_grant.as_str(),
            true,
        ),
        (
            "command reset",
            "",
            Some(repo_path),
            "'safe.directory'=''",
            false,
        ),
    ] {
        fs::write(home.join(".gitconfig"), config).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_bumpthis"));
        command
            .env_clear()
            .env("PATH", &path)
            .env("HOME", &home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GH_TOKEN", "offline-test-sentinel")
            .env(
                "GIT_CONFIG_COUNT",
                if indexed.is_some() { "2" } else { "1" },
            )
            .env("GIT_CONFIG_KEY_0", "http.extraHeader")
            .env("GIT_CONFIG_VALUE_0", "config-secret-sentinel")
            .env(
                "GIT_CONFIG_PARAMETERS",
                format!(r"'http.extraheader'='quoted '\''config-secret-sentinel' {parameters}"),
            );
        if let Some(value) = indexed {
            command
                .env("GIT_CONFIG_KEY_1", "safe.directory")
                .env("GIT_CONFIG_VALUE_1", value);
        }
        let output = command.current_dir(&repo.0).arg("next").output().unwrap();
        if trusted {
            assert_success(&["next", name], &output);
            assert_eq!(
                String::from_utf8_lossy(&output.stdout).trim(),
                "1.2.4 (patch)"
            );
        } else {
            assert!(!output.status.success(), "{name}");
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("dubious ownership"),
                "{name}: {output:?}"
            );
        }
    }
    assert!(repo.0.join("bin/called").exists(), "Git probe did not run");
}
