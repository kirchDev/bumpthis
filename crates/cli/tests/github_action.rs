#![cfg(target_os = "linux")]

use std::process::Command;

#[test]
fn runs_the_action_against_local_release_assets_and_git_history() {
    let output = Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/test-action.py"
        ))
        .arg(env!("CARGO_BIN_EXE_bumpthis"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
