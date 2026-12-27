use super::{Failure, Result};
use crate::gh::GhOutcome;

/// Ask gh for headers on every call so HTTP errors can be distinguished from
/// local failures. Only pagination callers need the headers on success.
pub(super) fn output(out: GhOutcome, include_headers: bool) -> Result<String> {
    let response = out.stdout.strip_prefix("HTTP/").and_then(|raw| {
        raw.split_once("\r\n\r\n")
            .or_else(|| raw.split_once("\n\n"))
    });
    if !out.timed_out && !out.stdout_truncated {
        match (out.exit_code, response) {
            (Some(0), Some((_, body))) if !include_headers => return Ok(body.to_owned()),
            (Some(0), _) => return Ok(out.stdout),
            (Some(1), Some((headers, body))) => {
                if let Some(code) = access_status(headers, body) {
                    return Err(Failure::GithubAccess(code));
                }
            }
            _ => {}
        }
    }
    // Never persist response text or stderr. Hook payloads can contain secrets.
    Err(Failure::Github(format!(
        "exit {:?}, timeout {}",
        out.exit_code, out.timed_out
    )))
}

fn access_status(headers: &str, body: &str) -> Option<u16> {
    let mut lines = headers.lines();
    let code = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    if matches!(code, 401 | 404) {
        return Some(code);
    }
    // GitHub also uses 403 for primary and secondary rate limits. Keep
    // unrecognized responses retryable, even if they have no rate headers.
    if code != 403 {
        return None;
    }
    let mut sso = false;
    for (name, value) in lines.filter_map(|line| line.split_once(':')) {
        if name.eq_ignore_ascii_case("retry-after")
            || (name.eq_ignore_ascii_case("x-ratelimit-remaining") && value.trim() == "0")
        {
            return None;
        }
        sso |= name.eq_ignore_ascii_case("x-github-sso");
    }
    let error = serde_json::from_str::<serde_json::Value>(body).ok();
    let message = error
        .as_ref()
        .and_then(|e| e.get("message")?.as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if message.contains("rate limit") || message.contains("abuse") {
        return None;
    }
    // SAML enforcement is signaled by the header even without a JSON message.
    if sso {
        return Some(code);
    }
    [
        "resource not accessible by",
        "must have admin rights",
        "requires admin access",
        "you do not have permission",
    ]
    .iter()
    .any(|prefix| message.starts_with(*prefix))
    .then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(status: u16, headers: &str, message: &str) -> GhOutcome {
        GhOutcome {
            stdout: format!(
                "HTTP/2.0 {status} Error\r\n{headers}\r\n{{\"message\":\"{message}\",\"private\":\"secret\"}}"
            ),
            stderr: "secret HTTP 404".into(),
            exit_code: Some(1),
            duration_ms: 1,
            timed_out: false,
            stdout_truncated: false,
            stderr_truncated: false,
        }
    }

    #[test]
    fn identifies_access_failures_without_exposing_payloads() {
        for code in [401, 403, 404] {
            let err = output(
                failed(code, "", "Resource not accessible by integration"),
                false,
            )
            .unwrap_err();
            assert!(matches!(err, Failure::GithubAccess(c) if c == code));
            assert!(!err.to_string().contains("secret"));
            if code == 404 {
                assert!(err.to_string().contains("missing or inaccessible"));
            }
        }
    }

    #[test]
    fn identifies_sso_denials_but_prioritizes_rate_limits() {
        let sso = "X-GitHub-SSO: required; url=https://example.org/secret\r\n";
        let denied = "Resource protected by organization SAML enforcement";
        let err = output(failed(403, sso, denied), false).unwrap_err();
        assert!(matches!(err, Failure::GithubAccess(403)));
        assert!(!err.to_string().contains("secret"));
        assert_eq!(
            access_status("2.0 403 Forbidden\nx-github-sso: required", ""),
            Some(403)
        );
        for out in [
            failed(403, &format!("{sso}Retry-After: 60\r\n"), denied),
            failed(403, &format!("X-RateLimit-Remaining: 0\r\n{sso}"), denied),
            failed(403, sso, "You have exceeded a secondary rate limit"),
            failed(429, sso, denied),
        ] {
            assert!(matches!(output(out, true), Err(Failure::Github(_))));
        }
    }

    #[test]
    fn keeps_throttling_and_ambiguous_errors_retryable() {
        let denied = "Resource not accessible by personal access token";
        let mut timeout = failed(404, "", "");
        timeout.timed_out = true;
        let mut truncated = failed(401, "", "");
        truncated.stdout_truncated = true;
        let mut local = failed(403, "", denied);
        local.stdout.clear();
        for out in [
            timeout,
            truncated,
            local,
            failed(403, "Retry-After: 60\r\n", denied),
            failed(403, "x-ratelimit-remaining: 0\r\n", denied),
            failed(403, "", "You have exceeded a secondary rate limit"),
            failed(403, "", "Unknown failure"),
            failed(429, "", denied),
            failed(503, "", denied),
        ] {
            let err = output(out, true).unwrap_err();
            assert!(matches!(err, Failure::Github(_)));
            assert!(!err.to_string().contains("secret"));
        }
    }

    #[test]
    fn preserves_pagination_and_strips_headers_for_json_and_empty_success() {
        let mut out = failed(200, "", "");
        out.exit_code = Some(0);
        out.stdout = "HTTP/2.0 200 OK\nLink: next\n\n[]".into();
        assert_eq!(output(out.clone(), true).unwrap(), out.stdout);
        assert_eq!(output(out.clone(), false).unwrap(), "[]");
        out.stdout = "HTTP/1.1 204 No Content\r\n\r\n".into();
        assert_eq!(output(out, false).unwrap(), "");
    }
}
