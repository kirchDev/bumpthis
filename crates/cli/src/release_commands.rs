use crate::{dry_run, release_pr::forge_error};
use bumpthis_config::ReleaseCommand;
use bumpthis_core::Diagnostic;
use bumpthis_forge::ReleaseSnapshot;
use bumpthis_git::ReleaseCheckout;
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

pub type Versions = BTreeMap<String, String>;

fn invalid(reason: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::new(
        "release.command",
        reason.to_string(),
        "Check the configured release command and its declared paths, then retry.",
    )
}

pub fn preview(
    plan: &mut dry_run::Plan,
    state: dry_run::State,
    phase: &str,
    command: &ReleaseCommand,
) {
    plan.add(
        state,
        format!("{phase}: {}", serde_json::json!(command.argv)),
    );
    for path in &command.paths {
        plan.add(
            dry_run::State::NotVerifiable,
            format!("Generated file {path}"),
        );
    }
}

fn execute(dir: &Path, command: &ReleaseCommand, versions: &Versions) -> Result<(), Diagnostic> {
    let (program, args) = command.argv.split_first().expect("validated command");
    #[cfg(windows)]
    if Path::new(program)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
    {
        return Err(invalid(
            "Windows batch files require an explicit command interpreter in argv.",
        ));
    }
    let executable = Path::new(program);
    let executable = if executable
        .parent()
        .is_some_and(|p| !p.as_os_str().is_empty())
    {
        dir.join(executable)
    } else {
        executable.to_owned()
    };
    let mut child = Command::new(executable);
    child.current_dir(dir).args(args).env_clear();
    if cfg!(windows)
        && let Some(root) = env::var_os("SystemRoot")
    {
        child.env("SystemRoot", root);
    }
    for name in std::iter::once("PATH").chain(command.env.iter().map(String::as_str)) {
        if let Some(value) = env::var_os(name) {
            child.env(name, value);
        }
    }
    let output = child
        .env(
            "BUMPTHIS_RELEASE_VERSIONS",
            serde_json::json!(versions).to_string(),
        )
        .output()
        .map_err(|e| invalid(format!("Could not run {program}: {e}")))?;
    if !output.status.success() {
        return Err(invalid(format!(
            "{program} exited with {}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(())
}

#[derive(PartialEq)]
enum Entry {
    File { digest: String, executable: bool },
    Link(PathBuf),
}

fn executable(_metadata: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        _metadata.permissions().mode() & 0o100 != 0
    }
    #[cfg(not(unix))]
    false
}

/// The file or link at `path`, or `None` for a directory or a missing path.
fn entry(path: &Path) -> Result<Option<Entry>, Diagnostic> {
    let metadata = match fs::symlink_metadata(path) {
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        metadata => metadata.map_err(invalid)?,
    };
    if metadata.is_symlink() {
        Ok(Some(Entry::Link(fs::read_link(path).map_err(invalid)?)))
    } else if metadata.is_dir() {
        Ok(None)
    } else if metadata.is_file() {
        Ok(Some(Entry::File {
            digest: bumpthis_forge::artifact_sha256(path).map_err(forge_error)?,
            executable: executable(&metadata),
        }))
    } else {
        Err(invalid(format!("Unsupported file {}", path.display())))
    }
}

fn inventory(root: &Path) -> Result<BTreeMap<PathBuf, Entry>, Diagnostic> {
    let mut files = BTreeMap::new();
    let mut directories = vec![root.to_owned()];
    while let Some(dir) = directories.pop() {
        for item in fs::read_dir(dir).map_err(invalid)? {
            let path = item.map_err(invalid)?.path();
            if path == root.join(".git") {
                continue;
            }
            match entry(&path)? {
                Some(info) => {
                    files.insert(path.strip_prefix(root).unwrap().to_owned(), info);
                }
                None => directories.push(path),
            }
        }
    }
    Ok(files)
}

pub fn check_paths<'a>(
    command: &ReleaseCommand,
    managed: impl Iterator<Item = &'a String> + Clone,
) -> Result<(), Diagnostic> {
    for path in &command.paths {
        if managed
            .clone()
            .any(|edit| Path::new(edit).starts_with(path) || Path::new(path).starts_with(edit))
        {
            return Err(invalid(format!(
                "Declared command path {path} overlaps a bumpthis-managed release path."
            )));
        }
    }
    Ok(())
}

pub fn before_commit(
    snapshot: &ReleaseSnapshot,
    edits: &mut bumpthis_forge::ReleaseEdits,
    command: &ReleaseCommand,
    versions: &Versions,
    dry_run: bool,
) -> Result<(), Diagnostic> {
    check_paths(command, edits.keys())?;
    let paths = command.paths.iter().map(String::as_str).collect::<Vec<_>>();
    for (name, entry) in
        bumpthis_git::read_root_files(snapshot.path(), snapshot.target.as_str(), &paths)?
    {
        if !matches!(entry, bumpthis_git::RootFile::Regular(bytes) if !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok())
        {
            return Err(invalid(format!(
                "Expected an existing UTF-8 text file at {name}."
            )));
        }
    }
    if dry_run {
        return Ok(());
    }
    let tree = snapshot.planned_tree(edits).map_err(forge_error)?;
    let checkout = ReleaseCheckout::new(
        snapshot.path(),
        snapshot.target.as_str(),
        Some(tree.as_str()),
    )?;
    let root = checkout.path();
    let before = inventory(root)?;
    execute(root, command, versions)?;
    let after = inventory(root)?;
    for path in before.keys() {
        if !after.contains_key(path) {
            return Err(invalid(format!(
                "Release command removed {}.",
                path.display()
            )));
        }
    }
    for (path, entry) in after {
        let old = before.get(&path);
        if old == Some(&entry) {
            continue;
        }
        let name = path
            .to_str()
            .ok_or_else(|| invalid("Expected UTF-8 output paths."))?
            .replace(std::path::MAIN_SEPARATOR, "/");
        if !command.paths.contains(&name) {
            return Err(invalid(format!(
                "Release command changed undeclared path {name}."
            )));
        }
        let was_executable = matches!(
            old,
            Some(Entry::File {
                executable: true,
                ..
            })
        );
        if matches!(old, Some(Entry::Link(_)))
            || !matches!(entry, Entry::File { executable, .. } if executable == was_executable)
        {
            return Err(invalid(format!(
                "Unsupported file type or mode change at {name}."
            )));
        }
        let content = String::from_utf8(checkout.normalized_bytes(&name)?).map_err(invalid)?;
        if content.contains('\0') {
            return Err(invalid(format!("Expected text in {name}.")));
        }
        edits.insert(name, Some(content));
    }
    Ok(())
}

/// Run the command in the fresh checkout that the packages are packed from.
pub fn before_publication(
    root: &Path,
    command: &ReleaseCommand,
    versions: &Versions,
) -> Result<(), Diagnostic> {
    let head = bumpthis_git::head_commit(root)?;
    // Every file in a fresh checkout is tracked. Git's own status can hide an edit
    // behind index flags or line-ending conversion.
    let tracked = inventory(root)?;
    execute(root, command, versions)?;
    if bumpthis_git::head_commit(root)? != head {
        return Err(invalid(
            "The before-publication command changed the checked-out commit.",
        ));
    }
    for (path, before) in tracked {
        if entry(&root.join(&path))? != Some(before) {
            return Err(invalid(format!(
                "The before-publication command changed tracked file {}.",
                path.display()
            )));
        }
    }
    Ok(())
}

pub fn after_publication(
    root: &Path,
    commit: &str,
    command: &ReleaseCommand,
    versions: &Versions,
) -> Result<(), Diagnostic> {
    let checkout = ReleaseCheckout::new(root, commit, None)?;
    execute(checkout.path(), command, versions)
}
