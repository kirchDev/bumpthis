use crate::{Diagnostic, ReleaseVersion, StableVersion, VersionScheme};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod ecosystems;

#[cfg_attr(feature = "config-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum VersionTarget {
    Npm,
    CratesIo,
    Pypi,
    Oci,
    Android,
    Apple,
    Maven,
    Nuget,
    Rubygems,
    Go,
    Helm,
    Debian,
    Vscode,
    Chrome,
}

#[cfg_attr(feature = "config-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChannelMapping {
    Base,
    Alpha,
    Beta,
    Rc,
}

impl VersionTarget {
    pub fn name(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::CratesIo => "crates-io",
            Self::Pypi => "pypi",
            Self::Oci => "oci",
            Self::Android => "android",
            Self::Apple => "apple",
            Self::Maven => "maven",
            Self::Nuget => "nuget",
            Self::Rubygems => "rubygems",
            Self::Go => "go",
            Self::Helm => "helm",
            Self::Debian => "debian",
            Self::Vscode => "vscode",
            Self::Chrome => "chrome",
        }
    }

    pub fn render(
        self,
        component: &str,
        scheme: VersionScheme,
        version: &ReleaseVersion,
        mapping: &BTreeMap<String, ChannelMapping>,
    ) -> TargetVersion {
        let main = version.as_str();
        let version_scheme = scheme;
        let scheme = scheme.implementation();
        let stable = scheme.parse_stable(main);
        let text = stable.as_ref().map_or(main, |v| scheme.version_text(v));
        let candidate = scheme.candidate_parts(text);
        let channel = candidate
            .as_ref()
            .map(|(_, channel, _)| channel.as_str())
            .or_else(|| version.preview_channel());
        let rule = channel.and_then(|channel| mapping.get(channel));
        let mapped = match (rule, &candidate) {
            (None, _) => Ok(text.to_owned()),
            (Some(ChannelMapping::Base), _) => {
                let base = candidate
                    .as_ref()
                    .map_or(text, |(base, _, _)| scheme.version_text(base));
                Ok(base.split(['+', '-']).next().unwrap().to_owned())
            }
            (Some(rule), Some((base, _, counter))) => {
                let channel = match rule {
                    ChannelMapping::Alpha => "alpha",
                    ChannelMapping::Beta => "beta",
                    ChannelMapping::Rc => "rc",
                    ChannelMapping::Base => unreachable!(),
                };
                let base = scheme.version_text(base);
                let (base, metadata) = base.split_at(base.find('+').unwrap_or(base.len()));
                Ok(format!("{base}-{channel}.{counter}{metadata}"))
            }
            (Some(_), None) => Err("A channel rename requires a numbered candidate."),
        };
        let rendered = mapped.and_then(|mapped| {
            let base = mapped.split(['+', '-']).next().unwrap();
            match self {
                Self::Npm | Self::CratesIo => {
                    if ReleaseVersion::parse_semver(&mapped).is_none()
                        && ReleaseVersion::parse_preview(&mapped).is_none()
                    {
                        return Err("Package versions require SemVer.");
                    }
                    if self == Self::Npm {
                        let max = 9_007_199_254_740_991;
                        if mapped.len() > 256
                            || !base
                                .split('.')
                                .all(|n| n.parse::<u64>().is_ok_and(|n| n <= max))
                        {
                            return Err("The version exceeds npm's SemVer limits.");
                        }
                    } else if !base.split('.').all(|n| n.parse::<u64>().is_ok()) {
                        return Err("Cargo requires numeric SemVer fields that fit in a u64.");
                    }
                    Ok(mapped)
                }
                Self::Pypi
                    if rule.is_none()
                        && matches!(
                            version_scheme,
                            VersionScheme::Pep440
                                | VersionScheme::FourPart
                                | VersionScheme::Sequential
                        )
                        && (stable.is_some() || candidate.is_some()) =>
                {
                    Ok(mapped)
                }
                Self::Pypi => python_version(&mapped)
                    .ok_or("PyPI requires a public version with a supported prerelease suffix."),
                Self::Oci => {
                    let tag = mapped.replace('+', "_");
                    if tag.len() > 128 {
                        return Err("An OCI tag can contain at most 128 characters.");
                    }
                    Ok(tag)
                }
                Self::Apple if mapped != base || StableVersion::parse(&mapped).is_none() => {
                    Err("Apple short versions require three dot-separated integers.")
                }
                Self::Maven | Self::Rubygems | Self::Debian => ecosystems::qualifier_version(
                    self,
                    &mapped,
                    version.preview_channel().filter(|_| rule.is_none()),
                ),
                Self::Go | Self::Nuget | Self::Helm => ecosystems::package_version(self, mapped),
                Self::Vscode if channel.is_some() && rule.is_none() => {
                    Err("VS Code requires an explicit mapping for a prerelease.")
                }
                Self::Vscode if mapped != base || StableVersion::parse(&mapped).is_none() => {
                    Err("VS Code requires three dot-separated numbers without a suffix.")
                }
                Self::Chrome if !ecosystems::chrome_version(&mapped) => Err(
                    "Chrome requires one to four integers from 0 to 65535, with at least one nonzero.",
                ),
                _ => Ok(mapped),
            }
        });
        let mut result = TargetVersion {
            component: component.into(),
            target: self,
            main_version: main.into(),
            version: None,
            mapping: rule.copied(),
            build_numbers: BTreeMap::new(),
            suggestion: (self == Self::Vscode && channel.is_some()).then(|| {
                let base = candidate.as_ref().map_or_else(
                    || text.split(['+', '-']).next().unwrap(),
                    |(base, _, _)| scheme.version_text(base),
                );
                ecosystems::vscode_suggestion(base)
            }),
            blocker: None,
        };
        match rendered {
            Ok(value) => {
                let candidate = value.split('+').next().unwrap().split_once('-');
                let suggestion = match self {
                    Self::Npm => candidate.map(|(_, suffix)| {
                        let channel = suffix.split('.').next().unwrap();
                        let tag = if channel.eq_ignore_ascii_case("latest") || digits(channel) {
                            "next"
                        } else {
                            channel
                        };
                        format!("Consider publishing with npm dist-tag '{tag}'.")
                    }),
                    Self::Oci if version_scheme != VersionScheme::Sequential => {
                        stable.as_ref().map(|version| {
                            format!(
                                "Consider a moving OCI tag '{}' for this major version.",
                                scheme.major_identifier(version)
                            )
                        })
                    }
                    _ => None,
                };
                result.suggestion = suggestion.or(result.suggestion);
                result.version = Some(value);
            }
            Err(reason) => {
                let remedy = if channel.is_none() {
                    "Choose a version this target can represent, or disable this version target."
                } else {
                    "Configure a compatible channel mapping, or disable this version target."
                };
                let remedy = result.suggestion.as_ref().map_or_else(
                    || remedy.to_owned(),
                    |suggestion| format!("{remedy} {suggestion}"),
                );
                result.block(reason, &remedy);
            }
        }
        result
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetVersion {
    pub component: String,
    pub target: VersionTarget,
    pub main_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mapping: Option<ChannelMapping>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub build_numbers: BTreeMap<String, u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocker: Option<Diagnostic>,
}

impl TargetVersion {
    pub fn block(&mut self, reason: &str, remedy: &str) {
        let value = self.version.as_deref().unwrap_or(&self.main_version);
        self.blocker = Some(Diagnostic::new(
            "release.version_target",
            format!(
                "Component '{}' target '{}' rejected {value} (main version {}). {reason}",
                self.component,
                self.target.name(),
                self.main_version
            ),
            remedy,
        ));
    }

    pub fn summary(&self) -> String {
        if let Some(error) = &self.blocker {
            return format!("{} {}", error.message, error.suggestion);
        }
        let mut summary = format!(
            "{} {}: {} → {}",
            self.component,
            self.target.name(),
            self.main_version,
            self.version
                .as_deref()
                .expect("a target has either a version or a blocker"),
        );
        for (path, number) in &self.build_numbers {
            summary.push_str(&format!(" ({path} build number {number})"));
        }
        if let Some(suggestion) = &self.suggestion {
            summary.push_str(&format!(". {suggestion}"));
        }
        summary
    }
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

fn python_version(text: &str) -> Option<String> {
    if text.contains('+') {
        return None;
    }
    let Some((base, suffix)) = text.split_once('-') else {
        return Some(text.to_owned());
    };
    if let Some(sha) = suffix.strip_prefix("snapshot.g")
        && matches!(sha.len(), 40 | 64)
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Some(format!("{base}.dev1{}", snapshot_decimal(sha)));
    }
    if let Some((date, counter)) = suffix
        .strip_prefix("nightly.")
        .and_then(|s| s.split_once('.'))
        && date.len() == 8
        && digits(date)
        && digits(counter)
        && !counter.starts_with('0')
    {
        return Some(format!("{base}.dev2{date}{counter:0>8}"));
    }
    let (channel, counter) = suffix.split_once('.')?;
    if !digits(counter) {
        return None;
    }
    let pre = match channel.to_ascii_lowercase().as_str() {
        "a" | "alpha" => "a",
        "b" | "beta" => "b",
        "c" | "rc" | "pre" | "preview" => "rc",
        _ => return None,
    };
    Some(format!("{base}{pre}{counter}"))
}

fn snapshot_decimal(sha: &str) -> String {
    // Match the bundled plugin's int('1' + sha, 16) at either Git hash width.
    let mut digits = vec![1u32];
    for hex in sha.chars() {
        let mut carry = hex.to_digit(16).unwrap();
        for digit in &mut digits {
            carry += *digit * 16;
            *digit = carry % 10;
            carry /= 10;
        }
        while carry > 0 {
            digits.push(carry % 10);
            carry /= 10;
        }
    }
    digits
        .into_iter()
        .rev()
        .map(|n| char::from_digit(n, 10).unwrap())
        .collect()
}

pub fn next_build_number(
    mode: &str,
    version: &str,
    previous: u64,
    android: bool,
) -> Result<u64, String> {
    let number = match mode {
        "increment" => previous.checked_add(1).ok_or("Build number overflow.")?,
        "semver" => {
            let core = version.split(['+', '-']).next().unwrap();
            let mut numbers = core.split('.');
            let mut part = |name, max| {
                numbers
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|n| *n <= max)
                    .ok_or_else(|| {
                        format!("SemVer {name} must be in 0..={max} for the build number.")
                    })
            };
            part("major", 2099)? * 1_000_000 + part("minor", 999)? * 1000 + part("patch", 999)?
        }
        _ => return Err(format!("Unknown build number strategy '{mode}'.")),
    };
    if number <= previous {
        return Err(format!(
            "Derived build number {number} must exceed existing build number {previous}. Use increment mode to advance the counter."
        ));
    }
    if android && number > 2_100_000_000 {
        return Err("Android versionCode exceeds 2100000000.".into());
    }
    Ok(number)
}
