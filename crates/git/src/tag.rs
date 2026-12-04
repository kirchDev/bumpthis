//! Matching and ordering stable SemVer tags.

use bumpthis_core::{Bump, VersionStage};
use std::{cmp::Ordering, fmt};

/// A stable SemVer version, preserving build metadata and arbitrary-length numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StableVersion(String);

impl StableVersion {
    pub fn parse(text: &str) -> Option<Self> {
        let (core, build) = text
            .split_once('+')
            .map_or((text, None), |(c, b)| (c, Some(b)));
        if let Some(build) = build
            && !build.split('.').all(|id| {
                !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return None;
        }
        let numbers = core.split('.');
        (numbers.clone().count() == 3
            && numbers.into_iter().all(|n| {
                !n.is_empty()
                    && n.bytes().all(|b| b.is_ascii_digit())
                    && (n == "0" || !n.starts_with('0'))
            }))
        .then(|| Self(text.to_owned()))
    }

    pub(crate) fn precedence(&self, other: &Self) -> Ordering {
        fn numbers(version: &str) -> impl Iterator<Item = (usize, &str)> {
            version
                .split('+')
                .next()
                .unwrap()
                .split('.')
                .map(|n| (n.len(), n))
        }
        numbers(&self.0).cmp(numbers(&other.0))
    }

    pub fn stage(&self) -> VersionStage {
        if self.0.starts_with("0.") {
            VersionStage::BelowOne
        } else {
            VersionStage::OneAndAbove
        }
    }

    /// Increment the chosen field at any precision, dropping build metadata.
    pub fn bumped(&self, bump: Bump) -> Option<Self> {
        let field = match bump {
            Bump::None => return None,
            Bump::Major => 0,
            Bump::Minor => 1,
            Bump::Patch => 2,
        };
        let core = self.0.split('+').next().unwrap();
        let mut parts: Vec<_> = core.split('.').collect();
        let number = parts[field];
        let prefix = number.trim_end_matches('9');
        let mut next = String::new();
        if let Some((last, rest)) = prefix.as_bytes().split_last() {
            next.push_str(str::from_utf8(rest).unwrap());
            next.push(char::from(last + 1));
        } else {
            next.push('1');
        }
        next.extend(std::iter::repeat_n('0', number.len() - prefix.len()));
        parts[field] = &next;
        parts[field + 1..].fill("0");
        Some(Self(parts.join(".")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for StableVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Half-open interval of stable releases, compared by SemVer precedence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionLine {
    lower: StableVersion,
    upper: StableVersion,
}

impl VersionLine {
    pub fn parse(text: &str) -> Option<Self> {
        let (lower, upper) = text
            .trim()
            .strip_prefix('[')?
            .strip_suffix(')')?
            .split_once(',')?;
        let bound = |text: &str| {
            let mut version = StableVersion::parse(text.trim())?;
            // Build metadata has no effect on interval membership or equality.
            if let Some(end) = version.0.find('+') {
                version.0.truncate(end);
            }
            Some(version)
        };
        let lower = bound(lower)?;
        let upper = bound(upper)?;
        lower
            .precedence(&upper)
            .is_lt()
            .then_some(Self { lower, upper })
    }

    pub fn contains(&self, version: &StableVersion) -> bool {
        !version.precedence(&self.lower).is_lt() && version.precedence(&self.upper).is_lt()
    }
}

impl fmt::Display for VersionLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}, {})", self.lower, self.upper)
    }
}

#[derive(Clone, Debug)]
pub struct TagFormat {
    prefix: String,
    suffix: String,
}

impl Default for TagFormat {
    fn default() -> Self {
        Self {
            prefix: "v".into(),
            suffix: String::new(),
        }
    }
}

impl TagFormat {
    pub fn version(&self, tag: &str) -> Option<StableVersion> {
        StableVersion::parse(tag.strip_prefix(&self.prefix)?.strip_suffix(&self.suffix)?)
    }
    /// Diagnose plausible stable release tags, ignoring labels and prereleases.
    pub fn unexpected_tag(&self, tag: &str) -> Option<crate::Error> {
        if self.version(tag).is_some() {
            return None;
        }
        let numeric = tag
            .strip_prefix(&self.prefix)
            .and_then(|v| v.strip_suffix(&self.suffix))
            .is_some_and(|v| {
                v.starts_with(|c: char| c.is_ascii_digit())
                    && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            });
        // A missing or extra "v" is also plausible inside a component namespace.
        let alternate = tag
            .strip_prefix(self.prefix.trim_end_matches('v'))
            .and_then(|v| v.strip_suffix(&self.suffix))
            .map(|v| v.strip_prefix(['v', 'V']).unwrap_or(v));
        let bare = tag
            .strip_prefix(['v', 'V'])
            .or_else(|| tag.strip_prefix("release-"))
            .or_else(|| tag.strip_prefix("release/"))
            .unwrap_or(tag);
        if !numeric
            && alternate.and_then(StableVersion::parse).is_none()
            && StableVersion::parse(bare).is_none()
        {
            return None;
        }
        let example = format!("{}1.2.3{}", self.prefix, self.suffix);
        Some(crate::Error::new(
            "doctor.unexpected_tag",
            format!("Tag '{tag}' does not match the stable release format and is ignored when choosing the last release."),
            format!("Tag the intended release commit using the configured format (for example {example}), or update tag-template."),
        ).at(bumpthis_core::Location::Tag(tag.into())))
    }
}

impl TagFormat {
    /// Resolve a component's optional override, or its conventional default.
    pub fn for_component(
        component: Option<&str>,
        template: Option<&str>,
    ) -> Result<Self, crate::Error> {
        let template = template.unwrap_or(if component.is_some() {
            "{component}-v{version}"
        } else {
            "v{version}"
        });
        let invalid = |message: &str, suggestion: &str| {
            crate::Error::new(
                "git.invalid_tag_template",
                format!("{message}: {template}"),
                suggestion,
            )
        };
        let (prefix, suffix) = template.split_once("{version}").ok_or_else(|| {
            invalid(
                "tag template needs exactly one {version}",
                "Include {version} exactly once in the tag template.",
            )
        })?;
        if template.matches("{component}").count() > 1 {
            return Err(invalid(
                "tag template accepts at most one {component}",
                "Remove the repeated {component} placeholder.",
            ));
        }
        let expand = |part: &str| {
            let literal = part.replace("{component}", "");
            if literal.contains(['{', '}']) {
                return Err(invalid(
                    "invalid tag template",
                    "Use one {version} and at most one {component} as placeholders.",
                ));
            }
            if part.contains("{component}") && component.is_none_or(str::is_empty) {
                return Err(invalid(
                    "tag template needs a component name",
                    "Supply the component name or remove {component} from the template.",
                ));
            }
            Ok(part.replace("{component}", component.unwrap_or("")))
        };
        Ok(Self {
            prefix: expand(prefix)?,
            suffix: expand(suffix)?,
        })
    }

    /// Reject configurations where two components could claim the same stable tag.
    pub fn validate_namespaces(formats: &[Self]) -> Result<(), crate::Error> {
        let patterns: Vec<_> = formats.iter().map(Pattern::new).collect();
        for (i, format) in formats.iter().enumerate() {
            for (j, other) in formats[..i].iter().enumerate() {
                if (format.prefix.starts_with(&other.prefix)
                    || other.prefix.starts_with(&format.prefix))
                    && (format.suffix.ends_with(&other.suffix)
                        || other.suffix.ends_with(&format.suffix))
                    && patterns[i].overlaps(&patterns[j])
                {
                    return Err(crate::Error::new(
                        "git.colliding_tag_namespaces",
                        format!(
                            "colliding tag namespaces: {}{{version}}{} and {}{{version}}{}",
                            format.prefix, format.suffix, other.prefix, other.suffix
                        ),
                        "Give the components distinct tag prefixes or suffixes.",
                    ));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Symbol {
    Byte(u8),
    Nonzero,
    Digit,
    Build,
}

impl Symbol {
    fn accepts(self, byte: u8) -> bool {
        match self {
            Self::Byte(literal) => literal == byte,
            Self::Nonzero => (b'1'..=b'9').contains(&byte),
            Self::Digit => byte.is_ascii_digit(),
            Self::Build => byte.is_ascii_alphanumeric() || byte == b'-',
        }
    }

    fn overlaps(self, other: Self) -> bool {
        match (self, other) {
            (Self::Byte(byte), symbol) | (symbol, Self::Byte(byte)) => symbol.accepts(byte),
            // The three character classes all contain '1'.
            _ => true,
        }
    }
}

/// A finite automaton for prefix + stable SemVer + suffix. Walking two
/// patterns together tests actual language overlap, including build metadata.
struct Pattern(Vec<Vec<(Option<Symbol>, usize)>>);

impl Pattern {
    fn append(&mut self, from: usize, symbol: Option<Symbol>) -> usize {
        let next = self.0.len();
        self.0[from].push((symbol, next));
        self.0.push(Vec::new());
        next
    }

    fn new(format: &TagFormat) -> Self {
        let mut pattern = Self(vec![Vec::new()]);
        let mut end = 0;
        for b in format.prefix.bytes() {
            end = pattern.append(end, Some(Symbol::Byte(b)));
        }
        for field in 0..3 {
            if field > 0 {
                end = pattern.append(end, Some(Symbol::Byte(b'.')));
            }
            let digits = pattern.append(end, Some(Symbol::Nonzero));
            pattern.0[digits].push((Some(Symbol::Digit), digits));
            end = pattern.append(end, Some(Symbol::Byte(b'0')));
            pattern.0[digits].push((None, end));
        }
        let build = pattern.append(end, Some(Symbol::Byte(b'+')));
        let identifier = pattern.append(build, Some(Symbol::Build));
        pattern.0[identifier].extend([
            (Some(Symbol::Build), identifier),
            (Some(Symbol::Byte(b'.')), build),
        ]);
        end = pattern.append(end, None);
        pattern.0[identifier].push((None, end));
        for b in format.suffix.bytes() {
            end = pattern.append(end, Some(Symbol::Byte(b)));
        }
        pattern
    }

    fn overlaps(&self, other: &Self) -> bool {
        let mut todo = vec![(0, 0)];
        let mut seen = std::collections::HashSet::new();
        while let Some((a, b)) = todo.pop() {
            if !seen.insert((a, b)) {
                continue;
            }
            if a + 1 == self.0.len() && b + 1 == other.0.len() {
                return true;
            }
            for &(right, next_b) in &other.0[b] {
                if right.is_none() {
                    todo.push((a, next_b));
                }
            }
            for &(left, next_a) in &self.0[a] {
                let Some(left) = left else {
                    todo.push((next_a, b));
                    continue;
                };
                for &(right, next_b) in &other.0[b] {
                    if right.is_some_and(|s| left.overlaps(s)) {
                        todo.push((next_a, next_b));
                    }
                }
            }
        }
        false
    }
}
