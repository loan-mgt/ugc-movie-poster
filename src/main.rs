use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use html_escape::decode_html_entities;
use serde_json::{Value, json};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, ResponseExt};
use url::Url;

const DEFAULT_INTERVAL_SECONDS: u64 = 3600;
const DEFAULT_TIMEOUT_SECONDS: u64 = 30;
const DEFAULT_PRIORITY: u8 = 3;
const DEFAULT_STATE_FILE: &str = "/data/state.json";
const TARGET_SECTION: &str = "cadeaux culture";

#[derive(Debug, Clone)]
struct Config {
    target_url: String,
    interval: Duration,
    timeout: Duration,
    ntfy_url: String,
    ntfy_topic: String,
    ntfy_token: Option<String>,
    ntfy_priority: u8,
    notify_on_first_run: bool,
    state_file: PathBuf,
}

impl Config {
    fn from_env() -> Result<Self, String> {
        Self::from_getter(|key| env::var(key).ok())
    }

    fn from_getter<F>(get: F) -> Result<Self, String>
    where
        F: Fn(&str) -> Option<String>,
    {
        let get_trimmed = |key: &str| {
            get(key)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let value_or =
            |key: &str, default: &str| get_trimmed(key).unwrap_or_else(|| default.to_string());

        let target_url = get_trimmed("TARGET_URL")
            .ok_or_else(|| "TARGET_URL is required (see .env.example)".to_string())?;
        validate_http_url("TARGET_URL", &target_url, true)?;

        let interval_seconds = parse_u64(
            &get_trimmed,
            "CHECK_INTERVAL_SECONDS",
            DEFAULT_INTERVAL_SECONDS,
        )?;
        if interval_seconds == 0 {
            return Err("CHECK_INTERVAL_SECONDS must be at least 1".into());
        }

        let timeout_seconds = parse_u64(
            &get_trimmed,
            "REQUEST_TIMEOUT_SECONDS",
            DEFAULT_TIMEOUT_SECONDS,
        )?;
        if timeout_seconds == 0 {
            return Err("REQUEST_TIMEOUT_SECONDS must be at least 1".into());
        }

        let ntfy_url = get_trimmed("NTFY_URL")
            .ok_or_else(|| "NTFY_URL is required (see .env.example)".to_string())?
            .trim_end_matches('/')
            .to_string();
        validate_http_url("NTFY_URL", &ntfy_url, false)?;

        let ntfy_topic = get_trimmed("NTFY_TOPIC")
            .ok_or_else(|| "NTFY_TOPIC is required (see .env.example)".to_string())?;
        let topic_valid = (1..=64).contains(&ntfy_topic.len())
            && ntfy_topic
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !topic_valid {
            return Err(
                "NTFY_TOPIC must be 1-64 characters using only letters, digits, '-' and '_'".into(),
            );
        }

        let ntfy_token = get_trimmed("NTFY_TOKEN");
        if let Some(token) = &ntfy_token
            && token.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err("NTFY_TOKEN must not contain whitespace or control characters".into());
        }

        let priority_raw = value_or("NTFY_PRIORITY", &DEFAULT_PRIORITY.to_string());
        let ntfy_priority: u8 = priority_raw
            .parse()
            .map_err(|_| "NTFY_PRIORITY must be an integer from 1 to 5".to_string())?;
        if !(1..=5).contains(&ntfy_priority) {
            return Err("NTFY_PRIORITY must be an integer from 1 to 5".into());
        }

        let notify_on_first_run = parse_bool(&get_trimmed, "NOTIFY_ON_FIRST_RUN", false)?;
        let state_file = PathBuf::from(value_or("STATE_FILE", DEFAULT_STATE_FILE));

        Ok(Self {
            target_url,
            interval: Duration::from_secs(interval_seconds),
            timeout: Duration::from_secs(timeout_seconds),
            ntfy_url,
            ntfy_topic,
            ntfy_token,
            ntfy_priority,
            notify_on_first_run,
            state_file,
        })
    }
}

fn parse_u64<F>(get: &F, key: &str, default: u64) -> Result<u64, String>
where
    F: Fn(&str) -> Option<String>,
{
    match get(key) {
        Some(raw) => raw
            .parse()
            .map_err(|_| format!("{key} must be a non-negative integer")),
        None => Ok(default),
    }
}

fn parse_bool<F>(get: &F, key: &str, default: bool) -> Result<bool, String>
where
    F: Fn(&str) -> Option<String>,
{
    match get(key) {
        None => Ok(default),
        Some(raw) => match raw.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Ok(true),
            "0" | "false" | "no" | "off" => Ok(false),
            _ => Err(format!("{key} must be true or false")),
        },
    }
}

fn validate_http_url(name: &str, value: &str, allow_query: bool) -> Result<(), String> {
    let parsed = Url::parse(value).map_err(|err| format!("{name} is not a valid URL: {err}"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(format!("{name} must be an absolute http(s) URL"));
    }
    if !allow_query && (parsed.query().is_some() || parsed.fragment().is_some()) {
        return Err(format!(
            "{name} must not contain a query string or fragment"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Poster {
    key: String,
    title: String,
    detail_url: Option<String>,
    image_url: Option<String>,
    points: String,
    release: String,
    available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Start {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    End {
        name: String,
    },
    Text(String),
}

fn find_bytes(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || from >= haystack.len() || haystack.len() - from < needle.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|pos| pos + from)
}

fn find_ascii_case_insensitive(haystack: &[u8], from: usize, needle: &str) -> Option<usize> {
    let needle = needle.as_bytes();
    if needle.is_empty() || from >= haystack.len() || haystack.len() - from < needle.len() {
        return None;
    }
    (from..=haystack.len() - needle.len())
        .find(|&index| haystack[index..index + needle.len()].eq_ignore_ascii_case(needle))
}

fn is_html_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | 0x0c)
}

fn parse_attrs(html: &str, mut index: usize) -> (Vec<(String, String)>, bool, usize) {
    let bytes = html.as_bytes();
    let mut attrs = Vec::new();
    let mut self_closing = false;

    loop {
        while index < bytes.len() && is_html_space(bytes[index]) {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        if bytes[index] == b'>' {
            index += 1;
            break;
        }
        if bytes[index] == b'/' {
            if index + 1 < bytes.len() && bytes[index + 1] == b'>' {
                self_closing = true;
                index += 2;
                break;
            }
            index += 1;
            continue;
        }

        let name_start = index;
        while index < bytes.len()
            && !is_html_space(bytes[index])
            && !matches!(bytes[index], b'=' | b'>' | b'/')
        {
            index += 1;
        }
        if index == name_start {
            index += 1;
            continue;
        }
        let name = html[name_start..index].to_ascii_lowercase();

        while index < bytes.len() && is_html_space(bytes[index]) {
            index += 1;
        }

        let mut value = String::new();
        if index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            while index < bytes.len() && is_html_space(bytes[index]) {
                index += 1;
            }
            if index < bytes.len() && (bytes[index] == b'"' || bytes[index] == b'\'') {
                let quote = bytes[index];
                index += 1;
                let value_start = index;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                value = decode_html_entities(&html[value_start..index]).into_owned();
                if index < bytes.len() {
                    index += 1;
                }
            } else {
                let value_start = index;
                while index < bytes.len() && !is_html_space(bytes[index]) && bytes[index] != b'>' {
                    index += 1;
                }
                value = decode_html_entities(&html[value_start..index]).into_owned();
            }
        }
        attrs.push((name, value));
    }

    (attrs, self_closing, index)
}

fn tokenize_html(html: &str) -> Vec<Token> {
    let bytes = html.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    let mut raw_text_tag: Option<String> = None;

    while index < bytes.len() {
        if let Some(tag) = raw_text_tag.take() {
            let closing = format!("</{tag}");
            match find_ascii_case_insensitive(bytes, index, &closing) {
                Some(position) => index = position,
                None => break,
            }
        }

        if bytes[index] != b'<' {
            let end = find_bytes(bytes, index, b"<").unwrap_or(bytes.len());
            let text = decode_html_entities(&html[index..end]).into_owned();
            if !text.is_empty() {
                tokens.push(Token::Text(text));
            }
            index = end;
            continue;
        }

        if bytes[index..].starts_with(b"<!--") {
            index = find_bytes(bytes, index + 4, b"-->")
                .map(|position| position + 3)
                .unwrap_or(bytes.len());
            continue;
        }
        if bytes[index..].starts_with(b"<![CDATA[") {
            index = find_bytes(bytes, index + 9, b"]]>")
                .map(|position| position + 3)
                .unwrap_or(bytes.len());
            continue;
        }
        if index + 1 < bytes.len() && matches!(bytes[index + 1], b'!' | b'?') {
            index = find_bytes(bytes, index + 2, b">")
                .map(|position| position + 1)
                .unwrap_or(bytes.len());
            continue;
        }

        if index + 1 < bytes.len() && bytes[index + 1] == b'/' {
            let mut cursor = index + 2;
            while cursor < bytes.len() && is_html_space(bytes[cursor]) {
                cursor += 1;
            }
            let name_start = cursor;
            while cursor < bytes.len()
                && (bytes[cursor].is_ascii_alphanumeric()
                    || matches!(bytes[cursor], b'-' | b'_' | b':'))
            {
                cursor += 1;
            }
            let name = html[name_start..cursor].to_ascii_lowercase();
            index = find_bytes(bytes, cursor, b">")
                .map(|position| position + 1)
                .unwrap_or(bytes.len());
            if !name.is_empty() {
                tokens.push(Token::End { name });
            }
            continue;
        }

        if index + 1 < bytes.len() && bytes[index + 1].is_ascii_alphabetic() {
            let mut cursor = index + 1;
            let name_start = cursor;
            while cursor < bytes.len()
                && (bytes[cursor].is_ascii_alphanumeric()
                    || matches!(bytes[cursor], b'-' | b'_' | b':'))
            {
                cursor += 1;
            }
            let name = html[name_start..cursor].to_ascii_lowercase();
            let (attrs, self_closing, next_index) = parse_attrs(html, cursor);
            index = next_index;
            if (name == "script" || name == "style") && !self_closing {
                raw_text_tag = Some(name.clone());
            }
            tokens.push(Token::Start {
                name,
                attrs,
                self_closing,
            });
            continue;
        }

        let end = find_bytes(bytes, index + 1, b"<").unwrap_or(bytes.len());
        let text = decode_html_entities(&html[index..end]).into_owned();
        if !text.is_empty() {
            tokens.push(Token::Text(text));
        }
        index = end;
    }

    tokens
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(attr_name, _)| attr_name == name)
        .map(|(_, value)| value.as_str())
}

fn has_class(attrs: &[(String, String)], class: &str) -> bool {
    attr(attrs, "class")
        .map(|classes| classes.split_whitespace().any(|item| item == class))
        .unwrap_or(false)
}

fn normalize_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Capture {
    Title,
    Points,
    Release,
}

impl Capture {
    fn tag(self) -> &'static str {
        match self {
            Self::Title => "h3",
            Self::Points => "p",
            Self::Release => "p",
        }
    }
}

#[derive(Default)]
struct ItemBuilder {
    div_depth: usize,
    image_src: Option<String>,
    title: String,
    points: String,
    release: String,
    cta_seen: bool,
    cta_href: Option<String>,
    cta_disabled: bool,
}

impl ItemBuilder {
    fn into_poster(self, base: Option<&Url>) -> Option<Poster> {
        let title = normalize_whitespace(&self.title);
        if title.is_empty() || !title_mentions_poster(&title) {
            return None;
        }

        let image_url = self
            .image_src
            .as_deref()
            .and_then(|raw| resolve_http_url(base, raw));
        let detail_url = if self.cta_seen && !self.cta_disabled {
            self.cta_href
                .as_deref()
                .and_then(|raw| resolve_http_url(base, raw))
        } else {
            None
        };
        let available = detail_url.is_some();
        let key = image_url
            .clone()
            .unwrap_or_else(|| format!("title:{}", title.to_lowercase()));

        Some(Poster {
            key,
            title,
            detail_url,
            image_url,
            points: normalize_whitespace(&self.points),
            release: normalize_whitespace(&self.release),
            available,
        })
    }
}

fn title_mentions_poster(title: &str) -> bool {
    let lower = title.to_lowercase();
    let mut from = 0;
    while let Some(relative) = lower[from..].find("affiche") {
        let start = from + relative;
        let end = start + "affiche".len();
        let before_ok = lower[..start]
            .chars()
            .next_back()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);

        let mut after = end;
        if lower[after..].starts_with('s') {
            after += 1;
        }
        let after_ok = lower[after..]
            .chars()
            .next()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);

        if before_ok && after_ok {
            return true;
        }
        from = end;
    }
    false
}

fn resolve_http_url(base: Option<&Url>, raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let mut resolved = match base {
        Some(base) => base.join(raw).ok()?,
        None => Url::parse(raw).ok()?,
    };
    if !matches!(resolved.scheme(), "http" | "https") {
        return None;
    }
    resolved.set_fragment(None);
    Some(resolved.to_string())
}

fn parse_posters(html: &str, page_url: &str) -> Vec<Poster> {
    let base = Url::parse(page_url).ok();
    let mut posters = Vec::new();
    let mut section = String::new();
    let mut in_h2 = false;
    let mut h2_text = String::new();
    let mut item: Option<ItemBuilder> = None;
    let mut capture: Option<Capture> = None;

    for token in tokenize_html(html) {
        match token {
            Token::Start {
                name,
                attrs,
                self_closing,
            } => {
                if name == "h2" && !self_closing {
                    in_h2 = true;
                    h2_text.clear();
                }

                if let Some(builder) = item.as_mut() {
                    if name == "div" && !self_closing {
                        builder.div_depth += 1;
                        continue;
                    }
                    match name.as_str() {
                        "img" => {
                            if builder.image_src.is_none()
                                && let Some(src) = attr(&attrs, "src")
                            {
                                let src = src.trim();
                                if !src.is_empty() {
                                    builder.image_src = Some(src.to_string());
                                }
                            }
                        }
                        "h3" => {
                            if builder.title.is_empty() {
                                capture = Some(Capture::Title);
                            }
                        }
                        "p" => {
                            if has_class(&attrs, "product-price") {
                                if builder.points.is_empty() {
                                    capture = Some(Capture::Points);
                                }
                            } else if has_class(&attrs, "p--medium") && builder.release.is_empty() {
                                capture = Some(Capture::Release);
                            }
                        }
                        "a" if !builder.cta_seen && has_class(&attrs, "cta") => {
                            builder.cta_seen = true;
                            let href = attr(&attrs, "href").unwrap_or("").trim();
                            let disabled = has_class(&attrs, "disabled")
                                || href.is_empty()
                                || href == "#"
                                || href.to_ascii_lowercase().starts_with("javascript:");
                            builder.cta_disabled = disabled;
                            if !disabled {
                                builder.cta_href = Some(href.to_string());
                            }
                        }
                        _ => {}
                    }
                } else if name == "div"
                    && !self_closing
                    && section == TARGET_SECTION
                    && has_class(&attrs, "catalog-list-item")
                {
                    item = Some(ItemBuilder {
                        div_depth: 1,
                        ..ItemBuilder::default()
                    });
                    capture = None;
                }
            }
            Token::End { name } => {
                if name == "h2" && in_h2 {
                    section = normalize_whitespace(&h2_text).to_lowercase();
                    in_h2 = false;
                    h2_text.clear();
                }

                if let Some(builder) = item.as_mut() {
                    if capture.map(|cap| cap.tag()) == Some(name.as_str()) {
                        capture = None;
                    }
                    if name == "div" {
                        builder.div_depth = builder.div_depth.saturating_sub(1);
                        if builder.div_depth == 0 {
                            let finished = item.take().expect("item exists while finalizing");
                            if let Some(poster) = finished.into_poster(base.as_ref()) {
                                posters.push(poster);
                            }
                            capture = None;
                        }
                    }
                }
            }
            Token::Text(text) => {
                if in_h2 {
                    h2_text.push_str(&text);
                }
                if let Some(builder) = item.as_mut()
                    && let Some(capture) = capture
                {
                    match capture {
                        Capture::Title => builder.title.push_str(&text),
                        Capture::Points => builder.points.push_str(&text),
                        Capture::Release => builder.release.push_str(&text),
                    }
                }
            }
        }
    }

    posters
}

#[allow(deprecated)] // Ring is smaller than aws-lc-rs; post-quantum key exchange is not needed here.
fn build_agent(config: &Config) -> Agent {
    let crypto_provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(crypto_provider)
        .build();

    Agent::config_builder()
        .timeout_global(Some(config.timeout))
        .user_agent(concat!("ugc-poster-watcher/", env!("CARGO_PKG_VERSION")))
        .tls_config(tls)
        .build()
        .new_agent()
}

fn fetch_catalog(agent: &Agent, target_url: &str) -> Result<(String, String), String> {
    let mut response = agent
        .get(target_url)
        .call()
        .map_err(|err| format!("GET {target_url} failed: {err}"))?;
    let final_url = response.get_uri().to_string();
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|err| format!("reading {final_url} failed: {err}"))?;
    Ok((final_url, body))
}

fn poster_display_name(title: &str) -> &str {
    const PREFIXES: [&str; 4] = [
        "Une affiche aux choix du film ",
        "Une affiche du film ",
        "Affiche aux choix du film ",
        "Affiche du film ",
    ];

    for prefix in PREFIXES {
        if title.len() > prefix.len()
            && title.is_char_boundary(prefix.len())
            && title[..prefix.len()].eq_ignore_ascii_case(prefix)
        {
            return &title[prefix.len()..];
        }
    }
    title
}

fn notification_payload(poster: &Poster, config: &Config, catalog_url: &str) -> Value {
    let mut lines = vec![
        poster.title.clone(),
        format!(
            "Status: {}",
            if poster.available {
                "Available to order"
            } else {
                "Sold out"
            }
        ),
    ];
    if !poster.points.is_empty() {
        lines.push(format!("Points: {}", poster.points));
    }
    if !poster.release.is_empty() {
        lines.push(format!("Release: {}", poster.release));
    }
    if let Some(image_url) = &poster.image_url {
        lines.push(format!("Poster: {image_url}"));
    }

    let click = poster.detail_url.as_deref().unwrap_or(catalog_url);
    json!({
        "topic": config.ntfy_topic,
        "title": format!("New movie poster: {}", poster_display_name(&poster.title)),
        "message": lines.join("\n"),
        "priority": config.ntfy_priority,
        "tags": ["movie_camera"],
        "click": click,
    })
}

fn send_notification(
    agent: &Agent,
    config: &Config,
    poster: &Poster,
    catalog_url: &str,
) -> Result<(), String> {
    let payload = notification_payload(poster, config, catalog_url);
    let endpoint = format!("{}/", config.ntfy_url.trim_end_matches('/'));
    let mut request = agent.post(&endpoint);
    if let Some(token) = &config.ntfy_token {
        request = request.header("Authorization", format!("Bearer {token}"));
    }

    let mut response = request
        .send_json(&payload)
        .map_err(|err| format!("POST {endpoint} failed: {err}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("ntfy returned HTTP {status}"));
    }
    let _ = response.body_mut().read_to_string();
    Ok(())
}

fn load_seen(path: &Path) -> Result<BTreeSet<String>, String> {
    let data =
        fs::read(path).map_err(|err| format!("reading state {} failed: {err}", path.display()))?;
    let entries: Vec<String> = serde_json::from_slice(&data).map_err(|err| {
        format!(
            "state {} is not a valid JSON string array: {err}",
            path.display()
        )
    })?;
    Ok(entries.into_iter().collect())
}

fn save_seen(path: &Path, seen: &BTreeSet<String>) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| {
            format!(
                "creating state directory {} failed: {err}",
                parent.display()
            )
        })?;
    }

    let entries: Vec<&String> = seen.iter().collect();
    let data = serde_json::to_vec_pretty(&entries)
        .map_err(|err| format!("serializing state failed: {err}"))?;
    let mut temp_name = path.as_os_str().to_os_string();
    temp_name.push(".tmp");
    let temp_path = PathBuf::from(temp_name);

    fs::write(&temp_path, data)
        .map_err(|err| format!("writing state {} failed: {err}", temp_path.display()))?;
    fs::rename(&temp_path, path)
        .map_err(|err| format!("replacing state {} failed: {err}", path.display()))
}

fn run_cycle(
    config: &Config,
    agent: &Agent,
    seen: &mut BTreeSet<String>,
    first_run: &mut bool,
) -> Result<(), String> {
    let (page_url, html) = fetch_catalog(agent, &config.target_url)?;
    let posters = parse_posters(&html, &page_url);
    if posters.is_empty() {
        return Err(
            "no movie posters found in the catalogue; the page structure may have changed".into(),
        );
    }

    let mut cycle_keys = BTreeSet::new();
    let mut current = Vec::new();
    for poster in posters {
        if cycle_keys.insert(poster.key.clone()) {
            current.push(poster);
        }
    }
    let total = current.len();
    let new_posters: Vec<Poster> = current
        .into_iter()
        .filter(|poster| !seen.contains(&poster.key))
        .collect();
    info(&format!(
        "checked catalogue: {total} movie poster(s), {} new",
        new_posters.len()
    ));

    if *first_run && !config.notify_on_first_run {
        let recorded = new_posters.len();
        for poster in &new_posters {
            seen.insert(poster.key.clone());
        }
        save_seen(&config.state_file, seen)?;
        *first_run = false;
        info(&format!(
            "first run: recorded {recorded} existing poster(s) without notifying"
        ));
        return Ok(());
    }

    if new_posters.is_empty() {
        *first_run = false;
        return Ok(());
    }

    let mut notified = 0usize;
    let mut notify_failures = 0usize;
    let mut state_failures = 0usize;

    for poster in &new_posters {
        match send_notification(agent, config, poster, &page_url) {
            Ok(()) => {
                seen.insert(poster.key.clone());
                match save_seen(&config.state_file, seen) {
                    Ok(()) => {
                        notified += 1;
                        info(&format!(
                            "notified: {} (available: {})",
                            poster.title, poster.available
                        ));
                    }
                    Err(err) => {
                        state_failures += 1;
                        error(&format!(
                            "notification sent for {} but state could not be saved: {err}",
                            poster.title
                        ));
                    }
                }
            }
            Err(err) => {
                notify_failures += 1;
                error(&format!("notification failed for {}: {err}", poster.title));
            }
        }
    }

    *first_run = false;
    if notify_failures > 0 || state_failures > 0 {
        return Err(format!(
            "{notified} notification(s) sent, {notify_failures} notification failure(s), {state_failures} state failure(s); failed notifications stay unseen and will be retried"
        ));
    }

    info(&format!("sent {notified} new poster notification(s)"));
    Ok(())
}

fn log(level: &str, message: &str) {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    eprintln!("{timestamp} {level} {message}");
}

fn info(message: &str) {
    log("INFO", message);
}

fn error(message: &str) {
    log("ERROR", message);
}

fn main() -> ExitCode {
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(err) => {
            error(&format!("configuration error: {err}"));
            return ExitCode::from(2);
        }
    };

    let state_exists = config.state_file.exists();
    let mut seen = if state_exists {
        match load_seen(&config.state_file) {
            Ok(seen) => seen,
            Err(err) => {
                error(&err);
                return ExitCode::from(1);
            }
        }
    } else {
        BTreeSet::new()
    };
    let mut first_run = !state_exists;
    let agent = build_agent(&config);

    info(&format!(
        "starting: target={} interval={}s ntfy={}",
        config.target_url,
        config.interval.as_secs(),
        config.ntfy_url
    ));

    loop {
        let started = Instant::now();
        if let Err(err) = run_cycle(&config, &agent, &mut seen, &mut first_run) {
            error(&err);
        }
        let wait = config.interval.saturating_sub(started.elapsed());
        if !wait.is_zero() {
            thread::sleep(wait);
        }
    }
}

#[cfg(test)]
mod tests;
