/// The Conventional Commits header and its optional message sections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub kind: String,
    pub scope: Option<String>,
    pub breaking: bool,
    pub description: String,
    pub body: Option<String>,
    pub footers: Vec<Footer>,
}

/// One trailer, in message order. Continuation lines belong to its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Footer {
    pub token: String,
    pub separator: FooterSeparator,
    pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FooterSeparator {
    Colon,
    Hash,
}

fn footer(line: &str) -> Option<Footer> {
    // Choose the first separator. Either spelling can also appear in the value.
    let (token, separator, value) = match (line.find(": "), line.find(" #")) {
        (colon, Some(hash)) if colon.is_none_or(|pos| hash < pos) => {
            (&line[..hash], FooterSeparator::Hash, &line[hash + 2..])
        }
        (Some(colon), _) => (&line[..colon], FooterSeparator::Colon, &line[colon + 2..]),
        _ => return None,
    };
    if token != "BREAKING CHANGE"
        && (token.is_empty() || !token.chars().all(|c| c.is_alphanumeric() || c == '-'))
    {
        return None;
    }
    Some(Footer {
        token: token.to_owned(),
        separator,
        value: value.to_owned(),
    })
}

/// A message that does not follow Conventional Commits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NonConventional {
    pub message: String,
}

/// Parse a complete commit message. Type and scope retain their original case.
pub fn parse(message: &str) -> Result<Commit, NonConventional> {
    parse_message(message).ok_or_else(|| NonConventional {
        message: message.to_owned(),
    })
}

fn parse_message(message: &str) -> Option<Commit> {
    let mut lines = message.lines();
    let (prefix, description) = lines.next()?.split_once(": ")?;
    if description.trim().is_empty() || lines.next().is_some_and(|line| !line.trim().is_empty()) {
        return None;
    }
    let breaking = prefix.ends_with('!');
    let prefix = prefix.strip_suffix('!').unwrap_or(prefix);
    let (kind, scope) = match prefix.split_once('(') {
        Some((kind, scope)) => {
            let scope = scope.strip_suffix(')')?;
            if scope.trim().is_empty() || scope.contains(['(', ')']) {
                return None;
            }
            (kind, Some(scope.to_owned()))
        }
        None => (prefix, None),
    };
    if kind.is_empty()
        || !kind
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
    {
        return None;
    }
    let mut body = Vec::new();
    let mut footers = Vec::<Footer>::new();
    let mut paragraph_start = true;
    for line in lines {
        if (paragraph_start || !footers.is_empty())
            && let Some(next) = footer(line)
        {
            footers.push(next);
        } else if let Some(last) = footers.last_mut() {
            last.value.push('\n');
            last.value.push_str(line);
        } else {
            body.push(line);
        }
        paragraph_start = line.trim().is_empty();
    }
    for footer in &mut footers {
        footer
            .value
            .truncate(footer.value.trim_end_matches('\n').len());
    }
    let body = body.join("\n");
    let body = body.trim_matches('\n');
    let breaking = breaking
        || footers.iter().any(|f| {
            matches!(f.token.as_str(), "BREAKING CHANGE" | "BREAKING-CHANGE")
                && f.separator == FooterSeparator::Colon
                && !f.value.trim().is_empty()
        });
    Some(Commit {
        kind: kind.to_owned(),
        scope,
        breaking,
        description: description.to_owned(),
        body: (!body.is_empty()).then(|| body.to_owned()),
        footers,
    })
}
