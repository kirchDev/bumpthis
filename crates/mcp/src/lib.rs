//! The MCP server behind `bumpthis mcp`: exposes the read-only functions of
//! `bumpthis-core` as tools over stdio.

#[cfg(test)]
mod tests {
    #[test]
    fn builds_as_mcp() {
        assert_eq!(env!("CARGO_PKG_NAME"), "bumpthis-mcp");
    }
}
