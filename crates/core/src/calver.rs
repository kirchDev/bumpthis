use crate::{
    Bump, ReleaseContext, ReleaseScheme, ReleaseVersion, ReleaseVersionError, StableVersion,
    UtcDate,
};
use std::{borrow::Cow, fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Period {
    Year,
    Month { padded: bool, day: Option<bool> },
    Week { padded: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Counters {
    None,
    Minor,
    Micro,
    Both,
}

impl Counters {
    fn fields(self) -> usize {
        match self {
            Self::None => 0,
            Self::Minor | Self::Micro => 1,
            Self::Both => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalVerPattern {
    short_year: bool,
    period: Period,
    counters: Counters,
}

impl CalVerPattern {
    pub(crate) const DEFAULT: Self = Self {
        short_year: false,
        period: Period::Month {
            padded: false,
            day: None,
        },
        counters: Counters::Micro,
    };

    pub fn has_counter(self) -> bool {
        self.counters != Counters::None
    }

    fn period(self, date: UtcDate) -> Result<String, ReleaseVersionError> {
        let (year, suffix) = match self.period {
            Period::Year => (date.year, String::new()),
            Period::Month { padded, day } => {
                let mut suffix = format!(".{}", field(date.month, padded));
                if let Some(padded) = day {
                    suffix.push('.');
                    suffix.push_str(&field(date.day, padded));
                }
                (date.year, suffix)
            }
            Period::Week { padded } => {
                let (year, week) = date.iso_week();
                (year, format!(".{}", field(week, padded)))
            }
        };
        let year = if self.short_year {
            year.checked_sub(2000)
                .ok_or(ReleaseVersionError::ShortYear(date))?
        } else {
            year
        };
        Ok(format!("{year}{suffix}"))
    }

    pub(crate) fn advance(
        self,
        date: UtcDate,
        bump: Bump,
        versions: impl Iterator<Item = impl AsRef<str>>,
    ) -> Result<StableVersion, ReleaseVersionError> {
        let period = self.period(date)?;
        let count = self.counters.fields();
        if count == 0 {
            return Ok(StableVersion(period));
        }
        let prefix = format!("{period}.");
        let best = versions
            .filter_map(|version| {
                let version = version.as_ref();
                let core = match version.split_once('+') {
                    Some((core, _)) => {
                        StableVersion::parse(version)?;
                        core
                    }
                    None => version,
                };
                let counters = core.strip_prefix(&prefix)?;
                let fields = counters.split('.');
                (fields.clone().count() == count && fields.into_iter().all(decimal))
                    .then(|| StableVersion(core.to_owned()))
            })
            .max_by(|a, b| self.compare(a, b));
        let Some(best) = best else {
            return Ok(StableVersion(prefix + if count == 2 { "0.0" } else { "0" }));
        };
        let counters = best.as_str().strip_prefix(&prefix).unwrap();
        let increment = crate::version::increment;
        let next = match counters.split_once('.') {
            Some((minor, _)) if bump >= Bump::Minor => format!("{}.0", increment(minor)),
            Some((minor, micro)) => format!("{minor}.{}", increment(micro)),
            None => increment(counters),
        };
        Ok(StableVersion(prefix + &next))
    }

    /// Recognize stable tags across pattern changes. The component's tag template
    /// provides the namespace. Counter selection additionally checks the active period.
    pub(crate) fn parse_tag(text: &str) -> Option<StableVersion> {
        if let Some(version) = StableVersion::parse(text) {
            return Some(version);
        }
        let mut fields = text.split('.');
        let year = fields.next()?;
        if year.len() > 4 || !decimal(year) {
            return None;
        }
        let fields = fields.collect::<Vec<_>>();
        let date = |n: &str, max| {
            n.len() <= 2
                && n.bytes().all(|b| b.is_ascii_digit())
                && n.parse::<u8>()
                    .is_ok_and(|value| (1..=max).contains(&value))
        };
        let matches = |date_fields: usize| {
            fields.len() - date_fields <= 2 && fields[date_fields..].iter().all(|n| decimal(n))
        };
        (matches(0)
            || fields.first().is_some_and(|n| date(n, 53) && matches(1))
            || matches!(fields.as_slice(), [month, day, ..] if date(month, 12) && date(day, 31) && matches(2)))
        .then(|| StableVersion(text.to_owned()))
    }
}

fn decimal(number: &str) -> bool {
    !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
        && (number == "0" || !number.starts_with('0'))
}

fn field(number: u8, padded: bool) -> String {
    if padded {
        format!("{number:02}")
    } else {
        number.to_string()
    }
}

impl Default for CalVerPattern {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl FromStr for CalVerPattern {
    type Err = &'static str;

    fn from_str(pattern: &str) -> Result<Self, Self::Err> {
        let mut fields = pattern.split('.').peekable();
        let short_year = match fields.next() {
            Some("YYYY") => false,
            Some("YY") => true,
            _ => return Err("the pattern must start with YYYY or YY"),
        };
        let period = match fields.peek().copied() {
            Some(token @ ("M" | "0M")) => {
                fields.next();
                let day = match fields.peek().copied() {
                    Some(token @ ("D" | "0D")) => {
                        fields.next();
                        Some(token == "0D")
                    }
                    _ => None,
                };
                Period::Month {
                    padded: token == "0M",
                    day,
                }
            }
            Some(token @ ("W" | "0W")) => {
                fields.next();
                Period::Week {
                    padded: token == "0W",
                }
            }
            _ => Period::Year,
        };
        let counters = match (fields.next(), fields.next(), fields.next()) {
            (None, None, None) => Counters::None,
            (Some("MINOR"), None, None) => Counters::Minor,
            (Some("MICRO"), None, None) => Counters::Micro,
            (Some("MINOR"), Some("MICRO"), None) => Counters::Both,
            _ => {
                return Err(
                    "after the year, use at most a month with optional day or an ISO week, followed by MINOR, MICRO, or MINOR.MICRO",
                );
            }
        };
        Ok(Self {
            short_year,
            period,
            counters,
        })
    }
}

impl fmt::Display for CalVerPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.short_year { "YY" } else { "YYYY" })?;
        match self.period {
            Period::Year => (),
            Period::Month { padded, day } => {
                f.write_str(if padded { ".0M" } else { ".M" })?;
                if let Some(padded) = day {
                    f.write_str(if padded { ".0D" } else { ".D" })?;
                }
            }
            Period::Week { padded } => f.write_str(if padded { ".0W" } else { ".W" })?,
        }
        f.write_str(match self.counters {
            Counters::None => "",
            Counters::Minor => ".MINOR",
            Counters::Micro => ".MICRO",
            Counters::Both => ".MINOR.MICRO",
        })
    }
}

impl crate::scheme::sealed::Sealed for CalVerPattern {}

impl ReleaseScheme for CalVerPattern {
    fn needs_date(&self) -> bool {
        true
    }

    fn parse_stable(&self, text: &str) -> Option<StableVersion> {
        Self::parse_tag(text)
    }

    fn prerelease_tag<'a>(&self, text: &'a str) -> Option<Cow<'a, str>> {
        (self.candidate_parts(text).is_some()
            || ReleaseVersion::parse_preview_with(text, self).is_some())
        .then_some(Cow::Borrowed(text))
    }

    fn next_release(
        &self,
        bump: Bump,
        _baseline: Option<&StableVersion>,
        _initial: &StableVersion,
        context: ReleaseContext<'_>,
    ) -> Result<Option<StableVersion>, ReleaseVersionError> {
        if bump == Bump::None {
            return Ok(None);
        }
        let date = context.date.ok_or(ReleaseVersionError::MissingDate)?;
        self.advance(date, bump, context.tags.iter().map(|(version, _)| version))
            .map(Some)
    }
}
