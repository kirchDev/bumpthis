// Forward Git to a file-only remote. Windows script fixtures also need a native entry point.
use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{self, Command},
};

fn git(script: &Path) -> Command {
    let bin = script.parent().unwrap();
    let root = bin.parent().unwrap();
    let path = env::var_os("PATH").unwrap();
    let path = env::join_paths(env::split_paths(&path).filter(|dir| dir != bin)).unwrap();
    let real_git = env!("FIXTURE_REAL_GIT");
    let mut cmd = Command::new(real_git);
    cmd.env("GIT_ALLOW_PROTOCOL", "file").env("PATH", &path);
    let remote = root
        .to_str()
        .unwrap()
        .replace(std::path::MAIN_SEPARATOR, "/");
    for host in ["github.com", "bitbucket.org", "gitlab.com", "codeberg.org"] {
        cmd.arg("-c").arg(format!(
            "url.{remote}.insteadOf=https://{host}/org/repo.git"
        ));
    }
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.iter().any(|arg| arg == "fetch") {
        let mut log = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(root.join("fetches"))
            .unwrap();
        writeln!(log, "fetch").unwrap();
    }
    let racing = root.join("racing-head");
    if args.iter().any(|arg| arg == "push") && racing.is_file() {
        let head = fs::read_to_string(&racing).unwrap();
        let run = |args: &[&str]| {
            assert!(
                Command::new(real_git)
                    .current_dir(root)
                    .env("PATH", &path)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        run(&["update-ref", "refs/heads/bumpthis/release/main", &head]);
        fs::rename(racing, root.join("raced")).unwrap();
        run(&[
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-qm",
            "feat: racing change",
        ]);
    }
    cmd
}

fn run(script: &Path, mut command: Command) -> ! {
    use std::process::Stdio;
    let out = command
        .args(env::args_os().skip(1))
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .output()
        .unwrap();
    std::io::stderr().write_all(&out.stderr).unwrap();
    if !out.status.success() && cfg!(windows) {
        let log = script.with_file_name("fixture-errors");
        let mut log = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(log)
            .unwrap();
        writeln!(
            log,
            "{}: {} ({}) {}",
            script.display(),
            out.status,
            env::current_dir().unwrap().display(),
            String::from_utf8_lossy(&out.stderr)
        )
        .unwrap();
    }
    process::exit(out.status.code().unwrap_or(1));
}

fn main() {
    let script = env::current_exe().unwrap().with_extension("");
    if script.file_name().unwrap() == "git" {
        run(&script, git(&script));
    }
    let body = fs::read(&script).unwrap();
    let mut command = if body.starts_with(b"#!/bin/sh") {
        let path = env::var_os("PATH").unwrap();
        let git = env::split_paths(&path)
            .filter(|dir| dir.join("git.exe").is_file())
            .map(|dir| dir.join("../usr/bin"))
            .find(|bin| bin.join("sh.exe").is_file())
            .expect("Git for Windows sh.exe");
        let mut paths = env::split_paths(&path);
        let path = paths.next().into_iter().chain([git.clone()]).chain(paths);
        let mut sh = Command::new(git.join("sh.exe"));
        sh.env("PATH", env::join_paths(path).unwrap());
        sh
    } else {
        Command::new("python")
    };
    command.arg(script.to_str().unwrap().replace('\\', "/"));
    run(&script, command);
}
