use std::process::Command;

#[test]
fn prints_the_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .arg("--version")
        .output()
        .expect("the bumpthis binary runs");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).expect("the output is UTF-8"),
        format!("bumpthis {}\n", env!("CARGO_PKG_VERSION"))
    );
}
