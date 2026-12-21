//! Parses provider rate-limit headers and classifies HTTP failures.
//!
//! Formats handled:
//! - `retry-after: 12` (seconds)
//! - Groq / OpenAI: `x-ratelimit-remaining-requests`, `x-ratelimit-remaining-tokens`,
//!   `x-ratelimit-reset-requests: 2m59.56s`, `x-ratelimit-reset-tokens: 7.66s`
//! - OpenRouter: `x-ratelimit-remaining`, `x-ratelimit-reset` (epoch milliseconds)

use reqwest::header::HeaderMap;
use serde::Serialize;

/// What the provider told us about remaining quota on the last response.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct RateInfo {
    pub remaining_requests: Option<u64>,
    pub remaining_tokens: Option<u64>,
    /// When the request quota resets (epoch ms).
    pub requests_reset_at: Option<i64>,
    /// When the token quota resets (epoch ms).
    pub tokens_reset_at: Option<i64>,
    /// Explicit "try again at" from `retry-after` (epoch ms).
    pub retry_at: Option<i64>,
}

impl RateInfo {
    /// If the response says a quota is used up, when that quota is free again.
    pub fn exhausted_until(&self) -> Option<i64> {
        let requests = (self.remaining_requests == Some(0))
            .then_some(self.requests_reset_at)
            .flatten();
        let tokens = (self.remaining_tokens == Some(0))
            .then_some(self.tokens_reset_at)
            .flatten();
        [requests, tokens, self.retry_at]
            .into_iter()
            .flatten()
            .max()
    }
}

pub fn parse_headers(headers: &HeaderMap, now_ms: i64) -> RateInfo {
    let get = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());

    let remaining_requests = get("x-ratelimit-remaining-requests")
        .or_else(|| get("x-ratelimit-remaining"))
        .and_then(|v| v.trim().parse().ok());
    let remaining_tokens = get("x-ratelimit-remaining-tokens").and_then(|v| v.trim().parse().ok());

    let requests_reset_at = get("x-ratelimit-reset-requests")
        .or_else(|| get("x-ratelimit-reset"))
        .and_then(|v| parse_reset(v, now_ms));
    let tokens_reset_at = get("x-ratelimit-reset-tokens").and_then(|v| parse_reset(v, now_ms));

    let retry_at = get("retry-after")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map(|secs| now_ms + (secs * 1000.0) as i64);

    RateInfo {
        remaining_requests,
        remaining_tokens,
        requests_reset_at,
        tokens_reset_at,
        retry_at,
    }
}

/// Parses a reset value into epoch ms. Accepts a duration (`1m30.5s`, `7.66s`,
/// `250ms`), epoch milliseconds, epoch seconds, or plain seconds-from-now.
pub fn parse_reset(value: &str, now_ms: i64) -> Option<i64> {
    let v = value.trim();
    if let Ok(n) = v.parse::<f64>() {
        return Some(if n > 1e12 {
            n as i64 // epoch ms
        } else if n > 1e9 {
            (n * 1000.0) as i64 // epoch seconds
        } else {
            now_ms + (n * 1000.0) as i64 // seconds from now
        });
    }
    parse_duration_ms(v).map(|ms| now_ms + ms)
}

/// Parses Go-style durations like `2h1m3.5s`, `7.66s`, `120ms`.
fn parse_duration_ms(v: &str) -> Option<i64> {
    let mut total = 0.0f64;
    let mut number = String::new();
    let mut chars = v.chars().peekable();
    let mut matched = false;
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() || c == '.' {
            number.push(c);
            continue;
        }
        let n: f64 = number.parse().ok()?;
        number.clear();
        let unit_ms = match c {
            'h' => 3_600_000.0,
            'm' if chars.peek() == Some(&'s') => {
                chars.next();
                1.0
            }
            'm' => 60_000.0,
            's' => 1000.0,
            _ => return None,
        };
        total += n * unit_ms;
        matched = true;
    }
    (matched && number.is_empty()).then_some(total as i64)
}

/// Why a request to one model failed, and what the router should do about it.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// Quota or rate limit hit: skip this model until `until` (epoch ms).
    RateLimited { until: i64, message: String },
    /// Request too big for this model's context or per-minute token cap.
    /// Skip it for this request only.
    TooLarge {
        message: String,
        /// Largest request the model accepts, when the error states it
        /// (Groq: "tokens per minute (TPM): Limit 8000, Requested 9234").
        limit: Option<u64>,
        /// Size of the refused request, in the provider's own token count.
        requested: Option<u64>,
    },
    /// Bad or missing key: skip every model of this provider until the key changes.
    Auth { message: String },
    /// Model removed or unknown: skip it for a long time.
    ModelUnavailable { until: i64, message: String },
    /// Server or network trouble: short cooldown, then retry.
    Transient { until: i64, message: String },
    /// Our request was invalid; switching models won't help.
    Fatal { message: String },
}

const MINUTE_MS: i64 = 60_000;

pub fn classify(status: u16, info: &RateInfo, body: &str, now_ms: i64) -> Failure {
    let message = extract_error_message(body)
        .map(|m| tidy_message(&m))
        .unwrap_or_else(|| format!("HTTP {status}"));
    let lower = message.to_lowercase();
    let too_large = lower.contains("context")
        || lower.contains("too large")
        || lower.contains("too long")
        || lower.contains("maximum")
        || lower.contains("reduce the length");

    match status {
        429 if too_large && lower.contains("request") => too_large_failure(message),
        429 => {
            let until = info
                .exhausted_until()
                .or(info.retry_at)
                .or(info.requests_reset_at)
                .unwrap_or(now_ms + MINUTE_MS)
                .max(now_ms + 1000);
            Failure::RateLimited { until, message }
        }
        402 => Failure::RateLimited {
            until: now_ms + 60 * MINUTE_MS,
            message,
        },
        401 | 403 => Failure::Auth { message },
        404 => Failure::ModelUnavailable {
            until: now_ms + 24 * 60 * MINUTE_MS,
            message,
        },
        400 | 413 | 422 if too_large => too_large_failure(message),
        413 => too_large_failure(message),
        408 | 500..=599 => Failure::Transient {
            until: now_ms + MINUTE_MS / 2,
            message,
        },
        _ => Failure::Fatal { message },
    }
}

/// Reads "Limit N, Requested M" from a too-large error. A limit on
/// *output* tokens says nothing about how big the input may be, so it is
/// ignored (the client caps the reply size with `max_tokens`).
fn too_large_failure(message: String) -> Failure {
    let lower = message.to_lowercase();
    let number_after = |label: &str| {
        let re =
            regex::Regex::new(&format!(r"{label}\s*:?\s*([0-9][0-9,]*)")).expect("static regex");
        re.captures(&lower)
            .and_then(|c| c[1].replace(',', "").parse::<u64>().ok())
    };
    let output_limit = lower.contains("output tokens");
    Failure::TooLarge {
        limit: if output_limit {
            None
        } else {
            number_after("limit")
        },
        requested: number_after("requested"),
        message,
    }
}

/// Shortens provider errors for the UI: drops account details (Groq puts
/// the organization id and service tier in every message) and long tails.
pub fn tidy_message(message: &str) -> String {
    let re =
        regex::Regex::new(r"\s*(in organization|service tier)\s+`[^`]*`").expect("static regex");
    let cleaned = re.replace_all(message.trim(), "");
    let cleaned = cleaned
        .split(" Need more tokens?")
        .next()
        .unwrap_or_default();
    const MAX: usize = 200;
    match cleaned.char_indices().nth(MAX) {
        Some((i, _)) => format!("{}…", &cleaned[..i]),
        None => cleaned.to_string(),
    }
}

fn extract_error_message(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let err = v.get("error")?;
    let msg = err
        .get("message")
        .and_then(|m| m.as_str())
        .or_else(|| err.as_str())?;
    Some(msg.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderName, HeaderValue};

    const NOW: i64 = 1_800_000_000_000;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    #[test]
    fn parses_go_durations() {
        assert_eq!(parse_duration_ms("7.66s"), Some(7660));
        assert_eq!(parse_duration_ms("2m59.5s"), Some(179_500));
        assert_eq!(parse_duration_ms("120ms"), Some(120));
        assert_eq!(parse_duration_ms("1h"), Some(3_600_000));
        assert_eq!(parse_duration_ms("abc"), None);
    }

    #[test]
    fn parses_reset_numbers() {
        assert_eq!(parse_reset("1800000060000", NOW), Some(1_800_000_060_000));
        assert_eq!(parse_reset("1800000060", NOW), Some(1_800_000_060_000));
        assert_eq!(parse_reset("30", NOW), Some(NOW + 30_000));
    }

    #[test]
    fn groq_headers_report_exhausted_requests() {
        let h = headers(&[
            ("x-ratelimit-remaining-requests", "0"),
            ("x-ratelimit-reset-requests", "1m"),
            ("x-ratelimit-remaining-tokens", "5000"),
            ("x-ratelimit-reset-tokens", "2s"),
        ]);
        let info = parse_headers(&h, NOW);
        assert_eq!(info.remaining_requests, Some(0));
        assert_eq!(info.remaining_tokens, Some(5000));
        assert_eq!(info.exhausted_until(), Some(NOW + 60_000));
    }

    #[test]
    fn openrouter_headers_parse_epoch_ms_reset() {
        let h = headers(&[
            ("x-ratelimit-remaining", "0"),
            ("x-ratelimit-reset", "1800000090000"),
        ]);
        let info = parse_headers(&h, NOW);
        assert_eq!(info.exhausted_until(), Some(1_800_000_090_000));
    }

    #[test]
    fn classifies_429_with_retry_after() {
        let info = parse_headers(&headers(&[("retry-after", "20")]), NOW);
        let f = classify(
            429,
            &info,
            r#"{"error":{"message":"Rate limit reached"}}"#,
            NOW,
        );
        assert_eq!(
            f,
            Failure::RateLimited {
                until: NOW + 20_000,
                message: "Rate limit reached".into()
            }
        );
    }

    #[test]
    fn classifies_429_without_headers_as_one_minute() {
        let f = classify(429, &RateInfo::default(), "", NOW);
        assert!(matches!(f, Failure::RateLimited { until, .. } if until == NOW + 60_000));
    }

    #[test]
    fn reads_groq_tpm_limit_and_hides_account_details() {
        let body = r#"{"error":{"message":"Request too large for model `qwen/qwen3.8-27b` in organization `org_abc123` service tier `on_demand` on tokens per minute (TPM): Limit 8,000, Requested 9234, please reduce your message size and try again. Need more tokens? Upgrade to Dev Tier today at https://console.groq.com/settings/billing","type":"tokens"}}"#;
        let f = classify(413, &RateInfo::default(), body, NOW);
        let Failure::TooLarge {
            message,
            limit,
            requested,
        } = f
        else {
            panic!("expected TooLarge, got {f:?}");
        };
        assert_eq!(limit, Some(8000));
        assert_eq!(requested, Some(9234));
        assert!(!message.contains("org_abc123"), "{message}");
        assert!(!message.contains("on_demand"), "{message}");
        assert!(!message.contains("Upgrade"), "{message}");
        assert!(
            message
                .starts_with("Request too large for model `qwen/qwen3.8-27b` on tokens per minute"),
            "{message}"
        );
    }

    #[test]
    fn output_token_limits_do_not_cap_input() {
        let body = r#"{"error":{"message":"Request too large for model `m` on output tokens per minute (OTPM): Limit 6000, Requested 32768"}}"#;
        let f = classify(413, &RateInfo::default(), body, NOW);
        assert!(
            matches!(
                f,
                Failure::TooLarge {
                    limit: None,
                    requested: Some(32768),
                    ..
                }
            ),
            "{f:?}"
        );
    }

    #[test]
    fn classifies_context_errors_as_too_large() {
        let body = r#"{"error":{"message":"This model's maximum context length is 8192 tokens"}}"#;
        assert!(matches!(
            classify(400, &RateInfo::default(), body, NOW),
            Failure::TooLarge { .. }
        ));
        let groq_tpm =
            r#"{"error":{"message":"Request too large for model on tokens per minute (TPM)"}}"#;
        assert!(matches!(
            classify(413, &RateInfo::default(), groq_tpm, NOW),
            Failure::TooLarge { .. }
        ));
    }

    #[test]
    fn classifies_auth_and_server_errors() {
        assert!(matches!(
            classify(401, &RateInfo::default(), "", NOW),
            Failure::Auth { .. }
        ));
        assert!(matches!(
            classify(503, &RateInfo::default(), "", NOW),
            Failure::Transient { .. }
        ));
        assert!(matches!(
            classify(
                400,
                &RateInfo::default(),
                r#"{"error":{"message":"bad role"}}"#,
                NOW
            ),
            Failure::Fatal { .. }
        ));
    }
}
