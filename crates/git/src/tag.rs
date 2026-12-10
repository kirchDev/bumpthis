//! Matching stable release tags.

use crate::StableVersion;
use bumpthis_core::VersionScheme;

#[derive(Clone, Debug)]
pub struct TagFormat {
    pub(crate) component: Option<String>,
    prefix: String,
    suffix: String,
}

impl Default for TagFormat {
    fn default() -> Self {
        Self {
            component: None,
            prefix: "v".into(),
            suffix: String::new(),
        }
    }
}

impl TagFormat {
    /// Render a planned tag in the same namespace used for reading releases.
    pub fn tag(&self, version: &str) -> String {
        format!("{}{version}{}", self.prefix, self.suffix)
    }

    pub fn version(&self, tag: &str) -> Option<StableVersion> {
        StableVersion::parse(self.version_text(tag)?)
    }

    /// Extract the text between this format's prefix and suffix.
    pub fn version_text<'a>(&self, tag: &'a str) -> Option<&'a str> {
        tag.strip_prefix(&self.prefix)?.strip_suffix(&self.suffix)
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
            component: component.map(str::to_owned),
            prefix: expand(prefix)?,
            suffix: expand(suffix)?,
        })
    }

    /// Reject configurations where two components could claim the same stable tag.
    pub fn validate_namespaces(formats: &[Self]) -> Result<(), crate::Error> {
        let configured: Vec<_> = formats
            .iter()
            .cloned()
            .map(|format| (format, VersionScheme::SemVer))
            .collect();
        Self::validate_scheme_namespaces(&configured)
    }

    pub fn validate_scheme_namespaces(
        formats: &[(Self, VersionScheme)],
    ) -> Result<(), crate::Error> {
        let patterns: Vec<_> = formats
            .iter()
            .map(|(format, scheme)| Pattern::new(format, *scheme))
            .collect();
        for (i, (format, _)) in formats.iter().enumerate() {
            for (j, (other, _)) in formats[..i].iter().enumerate() {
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

/// A finite automaton for the versions each tag template can claim.
struct Pattern(Vec<Vec<(Option<Symbol>, usize)>>);

impl Pattern {
    fn append(&mut self, from: usize, symbol: Option<Symbol>) -> usize {
        let next = self.0.len();
        self.0[from].push((symbol, next));
        self.0.push(Vec::new());
        next
    }

    fn new(format: &TagFormat, scheme: VersionScheme) -> Self {
        let mut pattern = Self(vec![Vec::new()]);
        let mut end = 0;
        for b in format.prefix.bytes() {
            end = pattern.append(end, Some(Symbol::Byte(b)));
        }
        end = match scheme {
            VersionScheme::Pep440 => pattern.pep440(end),
            VersionScheme::Sequential => pattern.decimal(end),
            VersionScheme::SemVer | VersionScheme::CalVer => pattern.semver(end),
        };
        for b in format.suffix.bytes() {
            end = pattern.append(end, Some(Symbol::Byte(b)));
        }
        pattern.append(end, None);
        pattern
    }

    fn semver(&mut self, mut end: usize) -> usize {
        for field in 0..3 {
            if field > 0 {
                end = self.append(end, Some(Symbol::Byte(b'.')));
            }
            end = self.decimal(end);
        }
        let build = self.append(end, Some(Symbol::Byte(b'+')));
        let identifier = self.append(build, Some(Symbol::Build));
        self.0[identifier].extend([
            (Some(Symbol::Build), identifier),
            (Some(Symbol::Byte(b'.')), build),
        ]);
        end = self.append(end, None);
        self.0[identifier].push((None, end));
        end
    }

    fn decimal(&mut self, start: usize) -> usize {
        let digits = self.append(start, Some(Symbol::Nonzero));
        self.0[digits].push((Some(Symbol::Digit), digits));
        let end = self.append(start, Some(Symbol::Byte(b'0')));
        self.0[digits].push((None, end));
        end
    }

    fn pep440(&mut self, start: usize) -> usize {
        let mut end = self.append(start, None);
        self.0[start].extend(b"vV".map(|b| (Some(Symbol::Byte(b)), end)));
        for field in 0..3 {
            if field > 0 {
                end = self.append(end, Some(Symbol::Byte(b'.')));
            }
            end = self.append(end, Some(Symbol::Digit));
            self.0[end].push((Some(Symbol::Digit), end));
        }
        let final_version = self.append(end, None);
        let implicit_post = self.append(end, Some(Symbol::Byte(b'-')));
        let implicit_counter = self.append(implicit_post, Some(Symbol::Digit));
        self.0[implicit_counter].extend([
            (Some(Symbol::Digit), implicit_counter),
            (None, final_version),
        ]);

        let label = self.separator(end);
        for spelling in [
            "post", "rev", "r", "a", "alpha", "b", "beta", "rc", "c", "pre", "preview",
        ] {
            let mut end = label;
            for b in spelling.bytes() {
                let next = self.append(end, Some(Symbol::Byte(b)));
                self.0[end].push((Some(Symbol::Byte(b.to_ascii_uppercase())), next));
                end = next;
            }
            let number = self.separator(end);
            self.0[number].extend([(Some(Symbol::Digit), number), (None, final_version)]);
        }
        final_version
    }

    fn separator(&mut self, end: usize) -> usize {
        let next = self.append(end, None);
        self.0[end].extend(b"-_.".map(|b| (Some(Symbol::Byte(b)), next)));
        next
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
