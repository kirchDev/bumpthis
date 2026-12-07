//! Store build identifiers accompany the public version in Expo and Salesforce files.
use super::{Changes, Result, Updater, VersionFile};
use serde::Deserialize;
use serde_json::value::RawValue;

#[derive(Deserialize)]
struct Salesforce<'a> {
    #[serde(rename = "packageDirectories", borrow)]
    directories: Vec<Directory<'a>>,
}

#[derive(Deserialize)]
struct Directory<'a> {
    #[serde(default)]
    default: bool,
    #[serde(rename = "versionNumber", borrow)]
    version: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct App<'a> {
    #[serde(borrow)]
    expo: Expo<'a>,
}

#[derive(Deserialize)]
struct Expo<'a> {
    #[serde(borrow)]
    version: &'a RawValue,
    #[serde(borrow)]
    ios: Option<Ios<'a>>,
    #[serde(borrow)]
    android: Option<Android<'a>>,
}

#[derive(Deserialize)]
struct Ios<'a> {
    #[serde(rename = "buildNumber", borrow)]
    build: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Android<'a> {
    #[serde(rename = "versionCode", borrow)]
    code: Option<&'a RawValue>,
}

pub(super) fn changes(file: &VersionFile, source: &str, version: &str) -> Result<Changes> {
    let mut changes = Changes::new();
    let mut field = |token: &RawValue, value: String, numeric: bool| -> Result<()> {
        let raw = token.get();
        let start = raw.as_ptr() as usize - source.as_ptr() as usize;
        let range = if raw.starts_with('"') {
            start + 1..start + raw.len() - 1
        } else if numeric && raw.parse::<u64>().is_ok() {
            start..start + raw.len()
        } else {
            return Err("Unexpected build or version field type.".into());
        };
        changes.push((range, value));
        Ok(())
    };
    if file.updater == Updater::Sfdx {
        let doc: Salesforce = serde_json::from_str(source).map_err(|e| e.to_string())?;
        let mut defaults = doc.directories.into_iter().filter(|d| d.default);
        let token = defaults
            .next()
            .and_then(|d| d.version)
            .ok_or("Missing default package versionNumber.")?;
        if defaults.next().is_some() {
            return Err("Multiple default package directories.".into());
        }
        field(token, format!("{version}.NEXT"), false)?;
    } else {
        let app: App = serde_json::from_str(source).map_err(|e| e.to_string())?;
        field(app.expo.version, version.into(), false)?;
        if let Some(build) = app.expo.ios.and_then(|ios| ios.build) {
            field(build, version.into(), false)?;
        }
        if let Some(code) = app.expo.android.and_then(|android| android.code) {
            let sdk = file
                .key
                .as_deref()
                .unwrap_or("0")
                .trim_start_matches(['~', '^', '>', '=', 'v', ' '])
                .split('.')
                .next()
                .unwrap();
            let mut value = sdk.parse::<u64>().map_err(|_| "Invalid Expo SDK major.")?;
            for (part, scale) in version
                .split('+')
                .next()
                .unwrap()
                .split('.')
                .zip([1000, 100, 100])
            {
                let part = part.parse::<u64>().map_err(|_| "Invalid Expo version.")?;
                value = value
                    .checked_mul(scale)
                    .and_then(|v| v.checked_add(part))
                    .ok_or("Expo version code overflow.")?;
            }
            field(code, value.to_string(), true)?;
        }
    }
    Ok(changes)
}
