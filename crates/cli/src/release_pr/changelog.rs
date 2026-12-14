fn is_title(line: &str) -> bool {
    let heading = line.trim_start_matches(' ');
    if line.len() - heading.len() > 3 {
        return false;
    }
    let Some(text) = heading.strip_prefix('#') else {
        return false;
    };
    if !text.starts_with([' ', '\t']) {
        return false;
    }
    let text = text.trim_matches([' ', '\t']);
    let without_hashes = text.trim_end_matches('#');
    let text = if without_hashes.ends_with([' ', '\t']) {
        without_hashes.trim_end_matches([' ', '\t'])
    } else {
        text
    };
    text.eq_ignore_ascii_case("Changelog")
}

fn insertion_point(old: &str) -> usize {
    let mut lines = old.split_inclusive('\n');
    let Some(first) = lines
        .next()
        .filter(|line| is_title(line.trim_end_matches(['\r', '\n'])))
    else {
        return 0;
    };
    first.len()
        + lines
            .take_while(|line| !line.starts_with('#'))
            .map(str::len)
            .sum::<usize>()
}

fn leading_separator(before: &str) -> &'static str {
    let Some(last_line) = before.lines().next_back() else {
        return "";
    };
    match (before.ends_with('\n'), last_line.trim().is_empty()) {
        (true, true) => "",
        (false, false) => "\n\n",
        _ => "\n",
    }
}

fn trailing_separator(after: &str) -> &'static str {
    if after.is_empty() { "" } else { "\n" }
}

pub(super) fn insert_sections(old: &str, sections: &str) -> String {
    let (before, after) = old.split_at(insertion_point(old));
    format!(
        "{before}{}{sections}{}{after}",
        leading_separator(before),
        trailing_separator(after)
    )
}

pub(crate) fn added_sections<'a>(old: &str, updated: &'a str) -> Option<&'a str> {
    let at = insertion_point(old);
    let (before, after) = old.split_at(at);
    let added_at = |before, after| {
        updated
            .strip_prefix(before)?
            .strip_suffix(after)?
            .strip_prefix(leading_separator(before))?
            .strip_suffix(trailing_separator(after))
    };
    added_at(before, after).or_else(|| {
        // A managed commit prepared before title-aware insertion put the whole old file last.
        (at != 0).then(|| added_at("", old)).flatten()
    })
}
