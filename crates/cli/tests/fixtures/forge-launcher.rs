// Forward Git to a file-only remote. Windows script fixtures also need a native entry point.
use std::{env, fs, io::Write, path::Path, process::Command};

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
    for host in [
        "github.com",
        "bitbucket.org",
        "gitlab.com",
        "codeberg.org",
        "gitea.test",
    ] {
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
    if args.iter().any(|arg| {
        let arg = arg.to_string_lossy();
        arg == "refs/heads/dev" || arg.ends_with(":refs/heads/dev")
    }) {
        let operation = if args.iter().any(|arg| arg == "push") {
            if let Ok(tip) = fs::read_to_string(root.join("race-dev")) {
                fs::remove_file(root.join("race-dev")).unwrap();
                run(&["update-ref", "refs/heads/dev", &tip]);
            }
            "push"
        } else {
            "read"
        };
        fs::write(root.join(format!("dev-{operation}")), "").unwrap();
    }
    let racing = root.join("racing-head");
    if args.iter().any(|arg| arg == "push") && racing.is_file() {
        let head = fs::read_to_string(&racing).unwrap();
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

fn run(mut command: Command) -> ! {
    command.args(env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        panic!("cannot start fixture: {}", command.exec());
    }
    #[cfg(windows)]
    std::process::exit(command.status().unwrap().code().unwrap_or(1));
}

// multiprocessing.connection uses message boundaries on Windows and a
// big-endian size on Unix streams. The last field carries curl's stdin.
fn forward_request(address: &str) {
    use std::io::{self, Read};
    let mut request = Vec::new();
    for arg in env::args().skip(1) {
        request.extend_from_slice(arg.as_bytes());
        request.push(0);
    }
    io::stdin().read_to_end(&mut request).unwrap();
    #[cfg(windows)]
    let mut pipe = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(address)
        .unwrap();
    #[cfg(unix)]
    let mut pipe = std::os::unix::net::UnixStream::connect(address).unwrap();
    #[cfg(unix)]
    pipe.write_all(&(request.len() as u32).to_be_bytes())
        .unwrap();
    pipe.write_all(&request).unwrap();
    #[cfg(unix)]
    let mut pipe = {
        let mut size = [0; 4];
        pipe.read_exact(&mut size).unwrap();
        pipe.take(u32::from_be_bytes(size).into())
    };
    // Each response starts with the exit status of this curl invocation.
    let mut status = [0];
    pipe.read_exact(&mut status).unwrap();
    io::copy(&mut pipe, &mut io::stdout()).unwrap();
    if status[0] != 0 {
        std::process::exit(status[0].into());
    }
}

fn main() {
    let script = env::current_exe().unwrap().with_extension("");
    if script.file_name().unwrap() == "git" {
        run(git(&script));
    }
    if script.file_name().unwrap() == "curl" {
        if let Ok(address) = fs::read_to_string(script.with_extension("ipc")) {
            return forward_request(&address);
        }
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
    command.env("PYTHONUTF8", "1");
    command.arg(script.to_str().unwrap().replace('\\', "/"));
    run(command);
}
