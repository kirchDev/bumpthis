//! Assemble a reviewed bumpthis commit for the external GitLab Catalog project.
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
};

use bumpthis_git::{RootFile, read_root_files, resolve_commit};
use clap::Parser;

const FILES: &[(&str, &str)] = &[
    (
        "integrations/gitlab/templates/bumpthis.yml",
        "templates/bumpthis.yml",
    ),
    (
        "integrations/gitlab/catalog/.gitlab-ci.yml",
        ".gitlab-ci.yml",
    ),
    ("integrations/gitlab/catalog/README.md", "README.md"),
    (
        "examples/gitlab/.gitlab-ci.yml",
        "examples/gitlab/.gitlab-ci.yml",
    ),
    ("LICENSE", "LICENSE"),
];

#[derive(Parser)]
struct Args {
    /// Full SHA of the reviewed source commit.
    commit: String,
    /// New directory for the Catalog project.
    output: PathBuf,
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    let root = Path::new(".");
    if args.commit.len() != 40 || resolve_commit(root, &args.commit)? != args.commit {
        return Err("expected the full SHA of a reviewed bumpthis commit".into());
    }
    let names: Vec<_> = FILES.iter().map(|&(source, _)| source).collect();
    let mut blobs = read_root_files(root, &args.commit, &names)?;
    let mut files = vec![("SOURCE_COMMIT", format!("{}\n", args.commit).into_bytes())];
    for &(source, target) in FILES {
        let Some(RootFile::Regular(contents)) = blobs.remove(source) else {
            return Err(format!("missing regular file {source} at {}", args.commit).into());
        };
        files.push((target, contents));
    }

    fs::create_dir(&args.output)?;
    for (name, contents) in files {
        let path = args.output.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, contents)?;
    }
    Ok(())
}
