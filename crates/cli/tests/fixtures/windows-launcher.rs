// Windows CreateProcess needs a native executable for each PATH fixture.
use std::{
    env, fs,
    process::{self, Command},
};

fn main() {
    let script = env::current_exe().unwrap().with_extension("");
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
    let script = script.to_str().unwrap().replace('\\', "/");
    let status = command
        .arg(script)
        .args(env::args_os().skip(1))
        .status()
        .unwrap();
    process::exit(status.code().unwrap_or(1));
}
