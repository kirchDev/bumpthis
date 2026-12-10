use crate::{Diagnostic, ReleaseVersion, StableVersion, VersionScheme};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
        let scheme = scheme.implementation();
        let stable = StableVersion::parse(main);
        let text = stable.as_ref().map_or(main, |v| scheme.version_text(v));
        let (public, metadata) = text.split_once('+').unwrap_or((text, ""));
        let (base, suffix) = public.split_once('-').unwrap_or((public, ""));
        let (channel, counter) = suffix.split_once('.').unwrap_or((suffix, ""));
        let rule = mapping.get(channel);
        let mapped = match rule {
            None => Ok(text.to_owned()),
            Some(ChannelMapping::Base) => Ok(base.to_owned()),
            Some(rule) if digits(counter) => {
                let channel = match rule {
                    ChannelMapping::Alpha => "alpha",
                    ChannelMapping::Beta => "beta",
                    ChannelMapping::Rc => "rc",
                    ChannelMapping::Base => unreachable!(),
                };
                let metadata = if metadata.is_empty() {
                    String::new()
                } else {
                    format!("+{metadata}")
                };
                Ok(format!("{base}-{channel}.{counter}{metadata}"))
            }
            Some(_) => Err("A channel rename requires a numbered candidate."),
        };
        let rendered = mapped.and_then(|mapped| {
            let public = mapped.split('+').next().unwrap();
            let base = public.split('-').next().unwrap();
            match self {
                Self::Npm => {
                    let max = 9_007_199_254_740_991;
                    if public.len() > 256
                        || !base
                            .split('.')
                            .all(|n| n.parse::<u64>().is_ok_and(|n| n <= max))
                    {
                        return Err("The version exceeds npm's SemVer limits.");
                    }
                    Ok(mapped)
                }
                Self::CratesIo if !base.split('.').all(|n| n.parse::<u64>().is_ok()) => {
                    Err("Cargo requires numeric SemVer fields that fit in a u64.")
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
                Self::Apple if mapped != base => {
                    Err("Apple short versions require three dot-separated integers.")
                }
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
            suggestion: None,
            blocker: None,
        };
        match rendered {
            Ok(value) => {
                let candidate = value.split('+').next().unwrap().split_once('-');
                result.suggestion = match self {
                    Self::Npm => candidate.map(|(_, suffix)| {
                        let channel = suffix.split('.').next().unwrap();
                        let tag = if channel.eq_ignore_ascii_case("latest") || digits(channel) {
                            "next"
                        } else {
                            channel
                        };
                        format!("Consider publishing with npm dist-tag '{tag}'.")
                    }),
                    Self::Oci => stable.as_ref().map(|version| {
                        format!(
                            "Consider a moving OCI tag '{}' for this major version.",
                            scheme.major_identifier(version)
                        )
                    }),
                    _ => None,
                };
                result.version = Some(value);
            }
            Err(reason) => {
                let remedy = if channel.is_empty() {
                    "Choose a version this target can represent, or disable this version target."
                } else {
                    "Configure a compatible channel mapping, or disable this version target."
                };
                result.block(reason, remedy);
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
