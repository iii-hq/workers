use super::*;
use iii_sdk::InputStream;
use ring::digest;
use std::collections::{BTreeMap, HashMap};
use tokio::io::AsyncReadExt;

#[derive(Deserialize, JsonSchema)]
pub struct Request {
    pub path_params: HashMap<String, String>,
    pub(crate) headers: HashMap<String, String>,
    pub request_body: InputStream,
}

fn depth_ok(value: &Value, left: usize) -> bool {
    match value {
        Value::Array(a) => left > 0 && a.iter().all(|v| depth_ok(v, left - 1)),
        Value::Object(o) => left > 0 && o.values().all(|v| depth_ok(v, left - 1)),
        _ => true,
    }
}

impl Request {
    pub async fn read(&mut self, bus: &dyn Bus, d: &Definition) -> Option<Option<Delivery>> {
        let hook = d.webhook.as_ref()?;
        let (header, prefix) = match hook.settings.signature {
            Signature::Github => ("x-hub-signature-256", "sha256="),
            Signature::Plain => ("x-signature-256", ""),
        };
        let sign = self.headers.get(header)?.strip_prefix(prefix)?;
        if sign.len() != 64
            || !sign.bytes().all(|b| b.is_ascii_hexdigit())
            || self
                .headers
                .get("content-length")
                .is_some_and(|s| s.parse::<usize>().unwrap_or(usize::MAX) > LIMIT)
        {
            return None;
        }
        let mut tag = [0; 32];
        for (i, b) in tag.iter_mut().enumerate() {
            *b = u8::from_str_radix(&sign[2 * i..2 * i + 2], 16).ok()?;
        }
        let mut raw = Vec::new();
        (&mut self.request_body)
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut raw)
            .await
            .ok()?;
        if raw.len() > LIMIT {
            return None;
        }
        let key = hook.key(bus, &d.id).await?;
        hmac::verify(&key, &raw, &tag).ok()?;
        if !self
            .headers
            .get("content-type")?
            .split(';')
            .next()?
            .trim()
            .eq_ignore_ascii_case("application/json")
        {
            return None;
        }
        let body: Value = serde_json::from_slice(&raw).ok()?;
        if !body.is_object() || !depth_ok(&body, 32) {
            return None;
        }
        let read = |path: &str, scalar: bool| -> Option<String> {
            if path == "event" {
                return self.headers.get("x-github-event").cloned();
            }
            let mut value = &body;
            for part in path.strip_prefix("body.")?.split('.') {
                value = if value.is_array() {
                    value.get(part.parse::<usize>().ok()?)?
                } else {
                    value.get(part)?
                };
            }
            match value {
                Value::Null => None,
                Value::Array(_) | Value::Object(_) if scalar => None,
                Value::String(s) => Some(s.clone()),
                _ => Some(value.to_string()),
            }
        };
        for f in &hook.settings.filters {
            if !read(&f.path, true).is_some_and(|v| f.values.contains(&v) != (f.op == "not_equals"))
            {
                return Some(None);
            }
        }
        let values: BTreeMap<_, String> = paths(d)
            .ok()?
            .into_iter()
            .map(|path| {
                (
                    path,
                    read(path, false)
                        .unwrap_or_default()
                        .chars()
                        .take(2000)
                        .collect(),
                )
            })
            .collect();
        let data = json!(values)
            .to_string()
            .replace('<', "\\u003c")
            .replace('>', "\\u003e");
        let hash = |bytes: &[u8]| -> [u8; 32] {
            digest::digest(&digest::SHA256, bytes)
                .as_ref()
                .try_into()
                .expect("SHA-256")
        };
        let id = self
            .headers
            .get("x-github-delivery")
            .or_else(|| self.headers.get("x-request-id"))
            .filter(|v| !v.is_empty())
            .map(|v| hash(v.as_bytes()));
        let mut delivery = Delivery {
            body: hash(&raw),
            id,
            at: 0,
            revision: d.revision,
            pending: Some(data),
            started: None,
            tag: vec![],
        };
        delivery.tag = hmac::sign(&key, &delivery.message(d)).as_ref().to_vec();
        Some(Some(delivery))
    }
}
