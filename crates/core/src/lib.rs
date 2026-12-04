//! The release logic of bumpthis: commit parsing, bump rules and changelog
//! rendering.
//!
//! This crate performs no I/O and depends on nothing that does — no
//! filesystem, process, network or clock. The CLI, the MCP server and a WASM
//! build call the same functions and get the same results.

#[cfg(test)]
mod tests {
    #[test]
    fn builds_as_core() {
        assert_eq!(env!("CARGO_PKG_NAME"), "bumpthis-core");
    }
}
