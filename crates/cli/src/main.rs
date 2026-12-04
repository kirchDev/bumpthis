//! The `bumpthis` command-line interface.

use clap::Parser;

/// Predicts and explains the next release version from Conventional Commits.
#[derive(Parser)]
#[command(name = "bumpthis", version, about)]
struct Cli {}

fn main() {
    let _cli = Cli::parse();
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::Cli;

    #[test]
    fn command_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
