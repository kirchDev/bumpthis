use super::ChangelogEntry;
use crate::{Diagnostic, ReleaseVersion};
use minijinja::{Environment, Error, UndefinedBehavior, context, value::Serde};
use serde::Serialize;

fn environment<'a>() -> Environment<'a> {
    let mut env = Environment::new();
    env.set_debug(true);
    let syntax = env
        .syntax()
        .to_builder()
        .keep_trailing_newline(true)
        .build()
        .expect("the default syntax remains valid with trailing newlines enabled");
    env.set_syntax(syntax);
    env.set_undefined_behavior(UndefinedBehavior::SemiStrict);
    env
}

fn invalid(source: &str, error: Error) -> Diagnostic {
    let line = error.line().unwrap_or(1);
    let column = error
        .range()
        .and_then(|span| source.get(..span.start))
        .map(|prefix| {
            prefix
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .chars()
                .count()
                + 1
        });
    let position = column.map_or_else(
        || format!("line {line}"),
        |col| format!("line {line}, column {col}"),
    );
    Diagnostic::new(
        "config.invalid_setting",
        format!("changelog-template at {position}: {error}"),
        "Check the template syntax and available values.",
    )
}

pub fn validate_template(source: &str) -> Result<(), Diagnostic> {
    environment()
        .template_from_str(source)
        .map(|_| ())
        .map_err(|e| invalid(source, e))
}

pub fn render_template<Id: Serialize>(
    source: &str,
    heading: &str,
    entries: &[ChangelogEntry<Id>],
    dependencies: &[(String, String)],
    notes: &[String],
) -> Result<String, Diagnostic> {
    let sections = entries
        .chunk_by(|a, b| a.section == b.section)
        .map(|group| {
            context! { name => &group[0].section, entries => Serde(group) }
        })
        .collect::<Vec<_>>();
    let dependencies = dependencies
        .iter()
        .map(|(name, version)| context! { name, version })
        .collect::<Vec<_>>();
    let body = environment()
        .render_str(
            source,
            context! { sections, dependencies, notes => Serde(notes) },
        )
        .map_err(|e| invalid(source, e))?;
    for (index, line) in body.lines().enumerate() {
        if let Some(label) = line
            .strip_prefix("# ")
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.rsplit_once(" ("))
            .map(|(label, _)| label)
            && ReleaseVersion::parse(label.rsplit(' ').next().unwrap_or(label)).is_some()
        {
            return Err(Diagnostic::new(
                "config.invalid_setting",
                format!(
                    "changelog-template output line {} looks like a release heading.",
                    index + 1
                ),
                "Use a different heading in the body.",
            ));
        }
    }
    let mut markdown = format!("# {heading}\n");
    if !body.is_empty() {
        markdown.push('\n');
        markdown.push_str(&body);
        if !body.ends_with('\n') {
            markdown.push('\n');
        }
    }
    Ok(markdown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_trailing_newlines_in_template_output() {
        let markdown = render_template::<String>("Details\n\n", "1.0.0", &[], &[], &[]).unwrap();

        assert_eq!(markdown, "# 1.0.0\n\nDetails\n\n");
    }
}
