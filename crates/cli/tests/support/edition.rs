use super::support::Repo;
use std::fs;

pub fn install(repo: &Repo, config: &str) {
    let plugin = "[plugins.edition]\nkind='version-file'\npath='edition.wasm'\nsha256='8a6dbf02e3130875f097a8121b5172e5739cec6e399ce4a77d88583aecedd0f8'";
    fs::write(repo.0.join("bumpthis.toml"), format!("{config}\n{plugin}")).unwrap();
    fs::write(
        repo.0.join("edition.wasm"),
        include_bytes!("../../../../examples/version-file-plugin/edition.wasm"),
    )
    .unwrap();
    fs::write(repo.0.join("EDITION"), "edition 1.0.0\n").unwrap();
    repo.git(&["add", "EDITION", "edition.wasm", "bumpthis.toml"]);
    repo.commit("feat: track edition");
}

pub const FILE: &str = "[[version-files]]\npath='EDITION'\nupdater='plugin'\nkey='edition'";
