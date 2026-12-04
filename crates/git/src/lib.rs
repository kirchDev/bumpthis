//! Reads commits and tags from a Git repository and hands them to
//! `bumpthis-core`. Git tags are the only release state bumpthis reads.

#[cfg(test)]
mod tests {
    #[test]
    fn builds_as_git() {
        assert_eq!(env!("CARGO_PKG_NAME"), "bumpthis-git");
    }
}
