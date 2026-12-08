use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt, OpenOptionsSyncExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

pub(super) fn read_bounded(reader: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(size_error(limit));
    }
    Ok(bytes)
}

fn size_error(limit: u64) -> io::Error {
    io::Error::other(format!("file exceeds the {limit}-byte size limit"))
}

fn read_regular(dir: &Dir, name: &str, limit: u64) -> io::Result<Vec<u8>> {
    if !dir.symlink_metadata(name)?.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No).nonblock(true);
    let file = dir.open_with(name, &options)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    if metadata.len() > limit {
        return Err(size_error(limit));
    }
    read_bounded(file, limit)
}

pub(super) fn read_repository(root: &Path, path: &str, limit: u64) -> io::Result<Vec<u8>> {
    let mut dir = Dir::open_ambient_dir(root, ambient_authority())?;
    let mut segments = path.split('/');
    let name = segments.next_back().expect("validated repository path");
    for segment in segments {
        dir = dir.open_dir_nofollow(segment)?;
    }
    read_regular(&dir, name, limit)
}

pub(super) fn cache_dir(create: bool) -> io::Result<Dir> {
    let root = dirs::cache_dir().ok_or_else(|| io::Error::other("cannot locate user cache"))?;
    if create {
        fs::create_dir_all(&root)?;
    }
    let mut dir = Dir::open_ambient_dir(root, ambient_authority())?;
    for name in ["bumpthis", "plugins"] {
        if create
            && let Err(e) = dir.create_dir(name)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
        dir = dir.open_dir_nofollow(name)?;
    }
    Ok(dir)
}

pub(super) fn read_cached(pin: &str, limit: u64) -> io::Result<Vec<u8>> {
    read_regular(&cache_dir(false)?, &pin.to_ascii_lowercase(), limit)
}
