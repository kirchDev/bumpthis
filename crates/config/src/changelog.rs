//! Validate presentation settings, including the dates recovered from managed release headings.
use bumpthis_core::{Diagnostic, changelog::ChangelogOptions};
use jiff::{civil::Date, fmt::strtime};
use std::collections::BTreeSet;

fn invalid(key: &str, why: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::new(
        "config.invalid_setting",
        format!("{key}: {why}"),
        "Check the changelog settings in the release configuration.",
    )
}

pub fn format_date(iso: &str, format: &str) -> Result<String, Diagnostic> {
    let date = iso
        .parse::<Date>()
        .map_err(|e| invalid("release date", e))?;
    strtime::format(format, date).map_err(|e| invalid("changelog-date-format", e))
}

pub fn read_date(text: &str, format: &str) -> Option<String> {
    let date = Date::strptime(format, text).ok()?;
    (strtime::format(format, date).ok()? == text).then(|| date.to_string())
}

pub(super) fn validate_date_format(format: &str) -> Result<(), Diagnostic> {
    for day in ["2026-01-05", "2028-02-29", "2029-12-31"] {
        let text = format_date(day, format)?;
        if text.contains(['(', ')'])
            || text.chars().any(char::is_control)
            || read_date(&text, format).as_deref() != Some(day)
        {
            return Err(invalid(
                "changelog-date-format",
                "use a single-line strftime date that preserves year, month and day and has no parentheses",
            ));
        }
    }
    Ok(())
}

pub(super) fn validate(options: &ChangelogOptions) -> Result<(), Diagnostic> {
    if let Some(template) = &options.changelog_template {
        bumpthis_core::changelog::validate_template(template)?;
    }
    if let Some(format) = &options.changelog_date_format {
        validate_date_format(format)?;
    }
    let mut kinds = BTreeSet::new();
    for entry in options.changelog_sections.iter().flatten() {
        let kind = entry.kind.to_ascii_lowercase();
        if kind.trim().is_empty() || kind.trim() != kind || !kinds.insert(kind.clone()) {
            return Err(invalid(
                "changelog-sections",
                format!("empty or repeated commit type '{}'", entry.kind),
            ));
        }
        if kind == "breaking" && entry.hidden {
            return Err(invalid(
                "changelog-sections",
                "breaking changes must remain visible",
            ));
        }
        if (!entry.hidden && entry.section.trim().is_empty())
            || entry.section.chars().any(char::is_control)
        {
            return Err(invalid(
                "changelog-sections",
                "use a single-line section name for each visible type",
            ));
        }
    }
    Ok(())
}
