use bumpthis_config::NotificationService;
use bumpthis_forge::{ConfirmedRelease, Tag};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env,
    io::Write,
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Outcome {
    Sent,
    Failed,
    Unknown,
    Skipped,
}

#[derive(Serialize)]
#[serde(transparent)]
pub(crate) struct Report(BTreeMap<String, Outcome>);

impl Report {
    pub fn print(&self, can_resend: bool) {
        for (target, outcome) in &self.0 {
            let status = match outcome {
                Outcome::Sent => "sent".to_owned(),
                Outcome::Failed => "failed; check the target configuration and service".to_owned(),
                Outcome::Unknown => {
                    "delivery unknown; resending may duplicate this message".to_owned()
                }
                Outcome::Skipped if can_resend => format!(
                    "skipped. Please check the destination and use --resend {target} if the announcement is missing"
                ),
                Outcome::Skipped => "skipped. Please check the destination and send the announcement manually if it is missing".to_owned(),
            };
            eprintln!("Notification {target}: {status}.");
        }
    }
}

pub(super) type Targets = BTreeMap<String, NotificationService>;

pub(super) fn dispatch(
    targets: &Targets,
    releases: &[(&Tag, ConfirmedRelease)],
    completed: bool,
    resend: &[String],
) -> Report {
    let lines: Option<Vec<_>> = releases
        .iter()
        .map(|(tag, record)| {
            let url = record
                .notes_url
                .as_deref()
                .filter(|url| url.starts_with("https://") && !url.contains(char::is_whitespace))?;
            let mut lines = vec![format!("Released {} — {url}", tag.as_str())];
            lines.extend(record.attachment_urls.iter().cloned());
            Some(lines.join("\n"))
        })
        .collect();
    let message = lines.map(|lines| lines.join("\n"));
    Report(
        targets
            .iter()
            .filter(|(name, _)| resend.is_empty() || resend.contains(name))
            .map(|(name, service)| {
                let outcome = if releases.is_empty() || (!completed && resend.is_empty()) {
                    Outcome::Skipped
                } else if let Some(message) = &message {
                    request(name, *service, message)
                        .map_or(Outcome::Failed, |(method, config)| send(method, &config))
                } else {
                    Outcome::Failed
                };
                (name.clone(), outcome)
            })
            .collect(),
    )
}

pub(super) fn configured(name: &str, service: NotificationService) -> bool {
    request(name, service, "").is_some()
}

fn request(
    name: &str,
    service: NotificationService,
    message: &str,
) -> Option<(&'static str, String)> {
    let prefix = format!("BUMPTHIS_NOTIFY_{}", name.to_ascii_uppercase());
    let mut url = env::var(format!("{prefix}_URL")).ok()?;
    if !url.starts_with("https://") || !url.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let mut config = String::new();
    let (method, body) = match service {
        NotificationService::Discord => (
            "POST",
            json!({"content":message, "allowed_mentions":{"parse":[]}}),
        ),
        NotificationService::Matrix => {
            use std::time::{SystemTime, UNIX_EPOCH};
            let token = env::var(format!("{prefix}_TOKEN")).ok()?;
            if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
                return None;
            }
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_nanos();
            url = format!(
                "{}/{}-{nonce}",
                url.trim_end_matches('/'),
                std::process::id()
            );
            config = format!(
                "header = {}\n",
                json!(format!("Authorization: Bearer {token}"))
            );
            ("PUT", json!({"msgtype":"m.text","body":message}))
        }
        NotificationService::Slack => ("POST", json!({"text":message,"mrkdwn":false})),
    };
    config.push_str(&format!(
        "url = {}\ndata-binary = {}\n",
        json!(url),
        Value::String(body.to_string())
    ));
    Some((method, config))
}

fn send(method: &str, config: &str) -> Outcome {
    // Keep webhook URLs and authorization headers off the command line. Disable
    // curlrc, redirects and retries so one attempt cannot fan out to other hosts.
    let Ok(mut child) = Command::new("curl")
        .args([
            "--disable",
            "--silent",
            "--globoff",
            "--proto",
            "=https",
            "--max-time",
            "15",
            "--request",
            method,
            "--header",
            "Content-Type: application/json",
            "--config",
            "-",
            "--output",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
            "--write-out",
            "%{http_code}",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Outcome::Failed;
    };
    let sent = child.stdin.take().unwrap().write_all(config.as_bytes());
    let Ok(output) = child.wait_with_output() else {
        return Outcome::Unknown;
    };
    if sent.is_err() || !output.status.success() {
        return Outcome::Unknown;
    }
    match std::str::from_utf8(&output.stdout)
        .ok()
        .and_then(|code| code.parse::<u16>().ok())
    {
        Some(200..=299) => Outcome::Sent,
        Some(408) => Outcome::Unknown,
        Some(300..=499) => Outcome::Failed,
        _ => Outcome::Unknown,
    }
}
