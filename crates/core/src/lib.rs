//! The release logic of bumpthis: commit parsing, bump rules and changelog
//! rendering.
//!
//! This crate performs no I/O and depends on nothing that does — no
//! filesystem, process, network or clock. The CLI, the MCP server and a WASM
//! build call the same functions and get the same results.

pub mod changelog;
pub mod overrides;
pub mod pull_request;

mod diagnostic;
pub use diagnostic::{Diagnostic, Location};

pub mod output;

mod bump;
pub use bump::{Bump, BumpReport, BumpRules, CommitDecision, Rule, VersionStage, bump};

mod dependents;
pub use dependents::{PendingReleases, dependency_paths, pending_components, pending_releases};

mod impact;
pub use impact::{ChangeImpact, impact_of_change};

mod candidate;
pub use candidate::{CandidateChannel, ReleaseVersion, candidate_version, highest_candidate};

mod calendar;
mod calver;
pub use calendar::{BuildChannel, UtcDate, snapshot};
pub use calver::CalVerPattern;

mod scheme;
pub use scheme::{Prerelease, ReleaseContext, ReleaseScheme, ReleaseVersionError, VersionScheme};

mod version_targets;
pub use version_targets::{ChannelMapping, TargetVersion, VersionTarget, next_build_number};

mod version;
pub use version::{StableVersion, VersionLine};

mod revert;
pub mod revert_markers;
pub use revert::{HistoryEffect, RevertTarget, bump_history};

mod lint;
pub use lint::{lint_message, type_warning};

mod parse;
pub use parse::{Commit, Footer, FooterSeparator, NonConventional, parse, valid_type};

#[cfg(test)]
mod tests;
