use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

pub fn write(path: &Path, script: &str) {
    // A concurrent fork could inherit a write descriptor from this process and cause ETXTBSY.
    let output = Command::new("sh")
        .args(["-c", r#"printf '%s' "$1" > "$2""#, "write-fixture", script])
        .arg(path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{path:?}: {output:?}");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}
