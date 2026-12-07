#![cfg(unix)]

use std::process::Command;

fn entrypoint() -> Command {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_bumpthis"));
    let mut cmd = Command::new("sh");
    cmd.arg(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/image-entrypoint.sh"
    ))
    .env_clear()
    .env(
        "PATH",
        format!("{}:/usr/bin:/bin", binary.parent().unwrap().display()),
    );
    cmd
}

#[test]
fn explicit_cli_arguments_take_precedence_over_provider_settings() {
    let out = entrypoint()
        .env("PLUGIN_COMMAND", "next")
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        concat!("bumpthis ", env!("CARGO_PKG_VERSION"))
    );
}
