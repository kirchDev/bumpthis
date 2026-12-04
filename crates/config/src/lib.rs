//! Loads the bumpthis configuration and hands it to `bumpthis-core`.

#[cfg(test)]
mod tests {
    #[test]
    fn builds_as_config() {
        assert_eq!(env!("CARGO_PKG_NAME"), "bumpthis-config");
    }
}
