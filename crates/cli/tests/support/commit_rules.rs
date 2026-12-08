use super::Repo;
use std::fs;

pub fn configure(repo: &Repo) {
    let bytes = wat::parse_str(include_str!(
        "../../../../examples/plugins/commit-rules.wat"
    ))
    .unwrap();
    let pin = "7874ece831adc80e05287e2a297223074fcedb01d02a4b76dc27313a7638d3ec";
    fs::write(repo.0.join("rules.wasm"), bytes).unwrap();
    fs::write(
        repo.0.join("bumpthis.toml"),
        format!("[plugins.legacy]\nkind='commit-rules'\npath='rules.wasm'\nsha256='{pin}'"),
    )
    .unwrap();
}
