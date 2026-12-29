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
                    request(name, *service, message).map_or(Outcome::Failed, |(method, config)| {
                        send(*service, method, &config)
                    })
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

// Compare the decoded key only. Keep other parameters (including their
// original escaping and order) intact when replacing all copies of wait.
fn is_wait(mut key: &str) -> bool {
    for (letter, encoded) in [('w', "%77"), ('a', "%61"), ('i', "%69"), ('t', "%74")] {
        let Some(rest) = key
            .strip_prefix(letter)
            .or_else(|| key.strip_prefix(encoded))
        else {
            return false;
        };
        key = rest;
    }
    key.is_empty()
}

fn discord_url(url: &str) -> String {
    let url = url.split('#').next().unwrap();
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let mut result = format!("{base}?wait=true");
    for parameter in query.split('&') {
        let key = parameter.split('=').next().unwrap();
        if !parameter.is_empty() && !is_wait(key) {
            result.push('&');
            result.push_str(parameter);
        }
    }
    result
}

fn discord_content(message: &str) -> String {
    // Budget UTF-16 units conservatively, keeping whole release and attachment
    // lines whenever possible. One target still gets a single message.
    const LIMIT: usize = 2000;
    if message.encode_utf16().count() <= LIMIT {
        return message.to_owned();
    }
    let mut remaining = LIMIT - 1;
    let mut prefix = String::new();
    for ch in message.chars() {
        if ch.len_utf16() > remaining {
            break;
        }
        remaining -= ch.len_utf16();
        prefix.push(ch);
    }
    if let Some(end) = prefix.rfind('\n') {
        prefix.truncate(end + 1);
    } else if let Some(end) = prefix.find(" — ") {
        prefix.truncate(end);
    }
    prefix.push('…');
    prefix
}

fn slack_payload(message: &str) -> Value {
    // Escape ampersands first so the entities introduced below survive intact.
    let text = message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    json!({"text":text,"mrkdwn":false})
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
        NotificationService::Discord => {
            url = discord_url(&url);
            (
                "POST",
                json!({"content":discord_content(message), "allowed_mentions":{"parse":[]}}),
            )
        }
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
            let body = json!({"msgtype":"m.text","body":message,"m.mentions":{}});
            ("PUT", body)
        }
        NotificationService::Slack => ("POST", slack_payload(message)),
    };
    config.push_str(&format!(
        "url = {}\ndata-binary = {}\n",
        json!(url),
        Value::String(body.to_string())
    ));
    Some((method, config))
}

fn send(service: NotificationService, method: &str, config: &str) -> Outcome {
    // Keep webhook URLs and authorization headers off the command line. Disable
    // curlrc, redirects and retries so one attempt cannot fan out to other hosts.
    let mut curl = Command::new("curl");
    curl.args([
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
        "--write-out",
        "\n%{http_code}",
    ]);
    let discord = matches!(service, NotificationService::Discord);
    if discord {
        curl.args(["--max-filesize", "1048576"]);
    } else {
        curl.args(["--output", if cfg!(windows) { "NUL" } else { "/dev/null" }]);
    }
    let Ok(mut child) = curl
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
    let Some(split) = output.stdout.iter().rposition(|b| *b == b'\n') else {
        return Outcome::Unknown;
    };
    match &output.stdout[split + 1..] {
        b"200" if discord => {
            // Execute Webhook with wait=true returns the created message.
            #[derive(serde::Deserialize)]
            struct Message {
                id: String,
            }
            match serde_json::from_slice::<Message>(&output.stdout[..split]) {
                Ok(message) if message.id.parse::<std::num::NonZeroU64>().is_ok() => Outcome::Sent,
                _ => Outcome::Unknown,
            }
        }
        [b'2', b'0'..=b'9', b'0'..=b'9'] if !discord => Outcome::Sent,
        b"408" => Outcome::Unknown,
        [b'3' | b'4', b'0'..=b'9', b'0'..=b'9'] => Outcome::Failed,
        _ => Outcome::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slack_escapes_only_control_characters_once() {
        let message = "Released v1_'é\"&<!here>&lt; — https://a.test/%26?x=1&y=2";
        assert_eq!(
            slack_payload(message),
            json!({
                "text": "Released v1_'é\"&amp;&lt;!here&gt;&amp;lt; — https://a.test/%26?x=1&amp;y=2",
                "mrkdwn": false
            })
        );
    }

    #[test]
    fn discord_replaces_only_the_wait_parameter() {
        for suffix in ["", "?", "?wait", "?wait=false&wait=true", "?#ignore"] {
            assert_eq!(
                discord_url(&format!("https://example.test/hook{suffix}")),
                "https://example.test/hook?wait=true"
            );
        }
        assert_eq!(
            discord_url("https://example.test/hook?thread_id=1&%77ait=0&waiting=wait&x=a%26b&x=c"),
            "https://example.test/hook?wait=true&thread_id=1&waiting=wait&x=a%26b&x=c"
        );
    }

    #[test]
    fn discord_limits_one_message_without_splitting_unicode_or_links() {
        let exact = format!("{}🚀", "é".repeat(1998));
        assert_eq!(discord_content(&exact), exact);
        assert_eq!(
            discord_content(&format!("{exact}a")),
            format!("{}…", "é".repeat(1998))
        );
        assert_eq!(
            discord_content(&"🚀".repeat(1001)),
            format!("{}…", "🚀".repeat(999))
        );
        let first = "Released v1 — https://example.test/v1";
        assert_eq!(
            discord_content(&format!("{first}\nhttps://example.test/{exact}")),
            format!("{first}\n…")
        );
        assert_eq!(discord_content(&format!("{first}/{exact}")), "Released v1…");
    }
}
