use bumpthis_config::changesets::{ChangeFile, invalid};
use bumpthis_core::Diagnostic;
use std::{fs, io::Write, path::PathBuf};

#[derive(clap::Args)]
pub struct Args {
    /// File name without the .md extension.
    name: String,
    /// Repository to use.
    #[arg(long, default_value = ".")]
    path: PathBuf,
    /// Component and bump, e.g. --component cli:minor. Use . for a root release.
    #[arg(long, required = true)]
    component: Vec<String>,
    /// Markdown release note.
    #[arg(long)]
    text: String,
}

pub fn run(args: Args, json: bool) -> Result<(), Diagnostic> {
    let name = &args.name;
    if name.is_empty()
        || name.eq_ignore_ascii_case("README")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(invalid(
            name,
            "use a file name containing letters, digits, hyphens or underscores",
        ));
    }
    let root = bumpthis_git::worktree_root(&args.path)?;
    let config = bumpthis_config::load_preview(&root)?.config;
    if let Some(head) = bumpthis_git::head_commit(&root)? {
        bumpthis_config::changesets::read(&root, &head, &config)?;
    }
    let path = format!("{}/{name}.md", config.changeset_dir);
    let mut source = String::from("---\n");
    for spec in args.component {
        let (component, bump) = spec
            .rsplit_once(':')
            .ok_or_else(|| invalid(&path, "expected component:bump"))?;
        if !matches!(bump, "patch" | "minor" | "major") {
            return Err(invalid(&path, "invalid bump"));
        }
        source.push_str(&format!(
            "{}: {bump}\n",
            serde_json::to_string(component).expect("string")
        ));
    }
    source.push_str(&format!("---\n\n{}\n", args.text.trim()));
    ChangeFile::parse(&path, source.as_bytes(), &config)?;
    let mut directory = root.clone();
    for part in config.changeset_dir.split('/') {
        directory.push(part);
        match fs::create_dir(&directory) {
            Ok(()) => (),
            Err(e)
                if e.kind() == std::io::ErrorKind::AlreadyExists
                    && fs::symlink_metadata(&directory).is_ok_and(|m| m.is_dir()) => {}
            Err(e) => return Err(invalid(&path, e)),
        }
    }
    let mut file = fs::File::create_new(root.join(&path)).map_err(|e| invalid(&path, e))?;
    file.write_all(source.as_bytes())
        .map_err(|e| invalid(&path, e))?;
    if json {
        crate::output::success("changeset", serde_json::json!({"path":path}));
    } else {
        println!("{path}");
    }
    Ok(())
}
