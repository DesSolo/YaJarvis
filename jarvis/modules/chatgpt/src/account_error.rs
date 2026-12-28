use serde_json::Value;
#[derive(Clone, Debug)]
pub struct Failure {
    pub reason: &'static str,
    pub retry: i64,
}
impl Failure {
    pub fn wire(&self) -> String {
        format!("CGACCOUNT|{}|{}", self.reason, self.retry)
    }
    pub fn parse(s: &str) -> Option<Self> {
        let mut p = s.split('|');
        if p.next() != Some("CGACCOUNT") {
            return None;
        }
        let reason = match p.next()? {
            "auth" => "auth",
            "limit" => "limit",
            "access" => "access",
            _ => return None,
        };
        Some(Self {
            reason,
            retry: p.next()?.parse().ok()?,
        })
    }
    pub fn message(&self) -> String {
        match self.reason {
            "auth" => "Нужно заново войти в аккаунт ChatGPT".into(),
            "access" => "Аккаунту недоступен этот сервис ChatGPT".into(),
            _ => "Ограничение ChatGPT: выберите другой аккаунт или повторите позже".into(),
        }
    }
}
pub fn classify(status: u16, p: &Value, retry: i64) -> Option<Failure> {
    let code = p["error"]["code"]
        .as_str()
        .or_else(|| p["detail"]["code"].as_str())
        .or_else(|| p["code"].as_str())
        .or_else(|| p["error"].as_str())
        .unwrap_or("");
    let reason = match code {
        "invalid_grant"
        | "invalid_token"
        | "token_expired"
        | "token_revoked"
        | "refresh_token_reused"
        | "refresh_token_expired"
        | "refresh_token_invalidated"
        | "account_deactivated"
        | "account_disabled" => "auth",
        "rate_limit_exceeded"
        | "usage_limit_reached"
        | "insufficient_quota"
        | "quota_exceeded"
        | "voice_usage_limit_reached" => "limit",
        "subscription_required" | "not_entitled" | "voice_not_available" => "access",
        _ if p.is_object() && status == 401 => "auth",
        _ if p.is_object() && status == 429 => "limit",
        _ => return None,
    };
    Some(Failure {
        reason,
        retry: retry.clamp(1, 86400),
    })
}
fn diagnostic(status: u16, p: &Value, retry: Option<i64>) -> String {
    // Do not log arbitrary upstream strings, response bodies, or headers.
    let mut reason = "unknown";
    for field in [
        "/error/code",
        "/detail/code",
        "/code",
        "/error/type",
        "/detail/type",
        "/error",
        "/detail",
    ] {
        if let Some(value) = p.pointer(field).and_then(Value::as_str) {
            match value {
                "rate_limit_exceeded"
                | "usage_limit_reached"
                | "insufficient_quota"
                | "quota_exceeded"
                | "voice_usage_limit_reached"
                | "too_many_requests"
                | "subscription_required"
                | "not_entitled"
                | "voice_not_available"
                | "invalid_grant"
                | "invalid_token"
                | "token_expired"
                | "unsupported_country_region_territory"
                | "access_denied" => {
                    reason = value;
                    break;
                }
                _ => {}
            }
        }
    }
    let number = |name: &str| {
        [&p["error"], &p["detail"], p]
            .iter()
            .find_map(|v| v[name].as_u64())
    };
    format!(
        "chatgpt_http status={status} reason={reason} retry_after_s={retry:?} resets_at={:?} resets_in_seconds={:?}",
        number("resets_at"),
        number("resets_in_seconds")
    )
}

pub(crate) async fn read_body(
    mut response: reqwest::Response,
) -> (reqwest::StatusCode, i64, Option<Value>) {
    let status = response.status();
    let retry_header = response
        .headers()
        .get("Retry-After")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok());
    let retry = retry_header.unwrap_or(60);
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len() + chunk.len() > 16384 {
                    return (status, retry, None);
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => return (status, retry, None),
        }
    }
    let payload = serde_json::from_slice::<Value>(&bytes).ok();
    eprintln!(
        "{}",
        diagnostic(
            status.as_u16(),
            payload.as_ref().unwrap_or(&Value::Null),
            retry_header
        )
    );
    (status, retry, payload)
}
pub async fn rejected(response: reqwest::Response) -> String {
    let (status, retry, payload) = read_body(response).await;
    let code = status.as_u16();
    if let Some(p) = payload {
        if let Some(f) = classify(code, &p, retry) {
            return f.wire();
        }
    }
    format!("ChatGPT ответил HTTP {code}; причина не подтверждает проблему аккаунта")
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn network_errors_do_not_rotate_accounts() {
        for status in [400, 403, 429, 500, 502, 503] {
            assert!(classify(status, &Value::Null, 60).is_none());
        }
        assert!(
            classify(
                403,
                &json!({"error":{"code":"unsupported_country_region_territory"}}),
                60
            )
            .is_none()
        );
        assert!(classify(400, &json!({"error":{"code":"invalid_voice"}}), 60).is_none());
    }
    #[test]
    fn diagnostic_only_reports_known_codes_and_server_timing() {
        let p = json!({"error":{"code":"private","type":"usage_limit_reached","resets_at":123,"message":"private"}});
        let line = diagnostic(429, &p, None);
        assert!(line.contains("reason=usage_limit_reached retry_after_s=None resets_at=Some(123)"));
        assert!(!line.contains("private"));
        assert!(
            diagnostic(429, &json!({"detail":"private"}), Some(42))
                .contains("reason=unknown retry_after_s=Some(42)")
        );
    }
    #[test]
    fn confirmed_account_errors_and_retry() {
        assert_eq!(
            classify(400, &json!({"error":"invalid_grant"}), 60)
                .unwrap()
                .reason,
            "auth"
        );
        let f = classify(429, &json!({"error":{"code":"rate_limit_exceeded"}}), 120).unwrap();
        assert_eq!(Failure::parse(&f.wire()).unwrap().retry, 120);
        assert!(Failure::parse("network timeout").is_none());
    }
}
