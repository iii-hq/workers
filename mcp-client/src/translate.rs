//! Pure translation of MCP wire JSON into the blocks the harness shows, the
//! per-result size cap, the texts of call failures, and the secret scrub of
//! every text and log line.

use std::collections::BTreeSet;
use std::io;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use serde_json::{Map, Value, json};
use tracing_subscriber::fmt::MakeWriter;

pub const REDACTED: &str = "[redacted]";

/// Replaces each non-empty secret in `text` with `[redacted]`, longest first
/// so a value that contains another goes whole. A secret that parses as a URL
/// is also replaced in its normalised form, the one reqwest prints.
pub fn scrub(text: &str, secrets: &[String]) -> String {
    let mut all: Vec<String> = Vec::new();
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        if let Ok(url) = url::Url::parse(secret) {
            all.push(url.into());
        }
        all.push(secret.clone());
    }
    all.sort_by_key(|s| std::cmp::Reverse(s.len()));
    all.iter()
        .fold(text.to_string(), |t, s| t.replace(s.as_str(), REDACTED))
}

static LIVE: Mutex<Vec<Weak<ServerSecrets>>> = Mutex::new(Vec::new());

/// The secret values one server task knows: those its references resolved
/// to, and those minted or loaded later. No `Debug`: the values are secrets.
pub struct ServerSecrets {
    resolved: Mutex<Vec<String>>,
    added: Mutex<Vec<String>>,
}

impl ServerSecrets {
    /// A new set, read by `all_secrets` for as long as it lives.
    pub fn new() -> Arc<ServerSecrets> {
        let set = Arc::new(ServerSecrets {
            resolved: Mutex::default(),
            added: Mutex::default(),
        });
        let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        live.retain(|w| w.strong_count() > 0);
        live.push(Arc::downgrade(&set));
        set
    }

    /// Replaces the values that came from references.
    pub fn set_resolved(&self, values: Vec<String>) {
        *self.resolved.lock().unwrap_or_else(PoisonError::into_inner) = values;
    }

    /// A value minted or loaded after the references were resolved.
    pub fn add(&self, value: &str) {
        let mut added = self.added.lock().unwrap_or_else(PoisonError::into_inner);
        if !value.is_empty() && !added.iter().any(|v| v == value) {
            added.push(value.into());
        }
    }

    /// The values that came from references: those the server uses now.
    pub fn resolved(&self) -> Vec<String> {
        self.resolved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn values(&self) -> Vec<String> {
        let mut values = self
            .resolved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        values.extend(
            self.added
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .cloned(),
        );
        values
    }
}

/// The values of every live set.
pub fn all_secrets() -> Vec<String> {
    let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    live.retain(|w| w.strong_count() > 0);
    live.iter()
        .filter_map(Weak::upgrade)
        .flat_map(|s| s.values())
        .collect()
}

/// A log writer that replaces every value of `all_secrets` before the bytes
/// reach the inner writer. The fmt layer writes one whole event per
/// `write_all`, so a value is never split across two writes.
pub struct ScrubWriter<M>(pub M);

impl<'a, M: MakeWriter<'a>> MakeWriter<'a> for ScrubWriter<M> {
    type Writer = ScrubWriter<M::Writer>;

    fn make_writer(&'a self) -> Self::Writer {
        ScrubWriter(self.0.make_writer())
    }
}

impl<W: io::Write> io::Write for ScrubWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = scrub(&String::from_utf8_lossy(buf), &all_secrets());
        self.0.write_all(text.as_bytes())?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Cap per result, measured on the JSON-escaped size of the text. The harness
/// caps a result at 256 KiB counting `content` and `details` together, so each
/// text is counted twice.
pub const CAP_BYTES: usize = 122_880;
pub const TOOL_CUT_HINT: &str = "narrow the query, lower `limit`, or page with the cursor";

/// Drops the top-level `_`-prefixed keys the schema does not declare (the
/// engine adds `_caller_worker_id`). A non-object payload becomes `{}`.
pub fn strip_args(payload: Value, declared: &BTreeSet<String>) -> Map<String, Value> {
    match payload {
        Value::Object(map) => map
            .into_iter()
            .filter(|(k, _)| !k.starts_with('_') || declared.contains(k))
            .collect(),
        _ => Map::new(),
    }
}

fn char_cost(c: char, levels: u8) -> usize {
    if levels == 0 || (c.is_ascii() && !c.is_ascii_control() && c != '"' && c != '\\') {
        return if levels == 0 { c.len_utf8() } else { 1 };
    }
    if !c.is_ascii() {
        return c.len_utf8();
    }
    let mut s = c.to_string();
    for _ in 0..levels {
        let q = serde_json::to_string(&s).unwrap_or_default();
        s = q[1..q.len() - 1].to_string();
    }
    s.len()
}

/// Byte length of `text` after `levels` rounds of JSON string escaping,
/// without the surrounding quotes.
pub fn escaped_len(text: &str, levels: u8) -> usize {
    text.chars().map(|c| char_cost(c, levels)).sum()
}

/// Longest prefix on a char boundary whose escaped length fits `budget`.
fn cut_prefix(text: &str, budget: usize, levels: u8) -> &str {
    let mut used = 0;
    for (i, c) in text.char_indices() {
        used += char_cost(c, levels);
        if used > budget {
            return &text[..i];
        }
    }
    text
}

#[derive(Clone, Copy)]
pub struct BlockCtx<'a> {
    pub server: &'a str,
    pub read_registered: bool,
    pub asked_uri: Option<&'a str>,
    pub many: bool,
}

fn text_block(t: impl Into<String>) -> Value {
    json!({"type": "text", "text": t.into()})
}

fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn contents(item: &Value, ctx: &BlockCtx) -> Option<Value> {
    let uri = str_field(item, "uri")?;
    if let Some(text) = str_field(item, "text") {
        let with_line = ctx.many || ctx.asked_uri != Some(uri);
        return Some(text_block(if with_line {
            format!("[{uri}]\n{text}")
        } else {
            text.to_string()
        }));
    }
    let blob = str_field(item, "blob")?;
    let mime = str_field(item, "mimeType").unwrap_or("application/octet-stream");
    if mime.starts_with("image/") {
        return Some(json!({"type": "image", "mime": mime, "data": blob}));
    }
    Some(text_block(format!(
        "[binary resource {uri}, {mime}, {} bytes, not shown]",
        blob.len()
    )))
}

fn try_block(item: &Value, ctx: &BlockCtx) -> Option<Value> {
    match str_field(item, "type") {
        Some("text") => Some(text_block(str_field(item, "text")?)),
        Some("image") => Some(
            json!({"type": "image", "mime": str_field(item, "mimeType")?, "data": str_field(item, "data")?}),
        ),
        Some("audio") => Some(text_block(format!(
            "[audio {}, {} bytes, not shown]",
            str_field(item, "mimeType")?,
            str_field(item, "data")?.len()
        ))),
        Some("resource") => contents(item.get("resource")?, ctx),
        Some("resource_link") => {
            let mut lines = vec![format!(
                "{}: {}",
                str_field(item, "name")?,
                str_field(item, "uri")?
            )];
            if let Some(d) = str_field(item, "description") {
                lines.push(d.to_string());
            }
            if ctx.read_registered {
                lines.push(format!(
                    "read it with `mcp::{}::resources::read`",
                    ctx.server
                ));
            }
            Some(text_block(lines.join("\n")))
        }
        None => contents(item, ctx),
        _ => None,
    }
}

/// One MCP content block (or bare resource contents) as an output block.
pub fn block(item: &Value, ctx: &BlockCtx) -> Value {
    try_block(item, ctx).unwrap_or_else(|| text_block(item.to_string()))
}

/// JSON framing of one more block (`{"type":"text","text":""},`), counted twice by the harness.
const BLOCK_OVERHEAD: usize = 32;

pub fn cap_blocks(blocks: Vec<Value>, cut_note: &str) -> Vec<Value> {
    cap_to(blocks, CAP_BYTES, cut_note, 1).0
}

/// Keeps blocks while their `levels`-times escaped size fits `budget`; the
/// block that crosses is cut and ends the list. The flag tells a cut.
fn cap_to(blocks: Vec<Value>, budget: usize, cut_note: &str, levels: u8) -> (Vec<Value>, bool) {
    let mut left = budget;
    let mut out = Vec::new();
    for mut b in blocks {
        let oh = if out.is_empty() { 0 } else { BLOCK_OVERHEAD };
        if b["type"] == "image" {
            let data = b["data"].as_str().unwrap_or("");
            let n = escaped_len(data, levels);
            if n + oh <= left {
                left -= n + oh;
                out.push(b);
                continue;
            }
            let n = data.len();
            let mime = b["mime"].as_str().unwrap_or("");
            b = text_block(format!("[image {mime}, {n} bytes, not shown]"));
        }
        let text = b["text"].as_str().unwrap_or("");
        let n = escaped_len(text, levels);
        if n + oh <= left {
            left -= n + oh;
            out.push(b);
        } else {
            let cut = format!(
                "{}\n{cut_note}",
                cut_prefix(text, left.saturating_sub(oh), levels)
            );
            out.push(text_block(cut));
            return (out, true);
        }
    }
    (out, false)
}

pub const READ_CUT_NOTE: &str = "resource cut at 120 KiB";
pub const PROMPT_CUT_NOTE: &str = "prompt cut at 120 KiB";

/// JSON framing of one prompt message, counted twice.
const MESSAGE_OVERHEAD: usize = 128;

fn array<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

/// A `resources/read` result as `{content: [...]}`.
pub fn read_result(result: &Value, asked_uri: &str, ctx: &BlockCtx) -> Value {
    let items = array(result, "contents");
    let ctx = BlockCtx {
        asked_uri: Some(asked_uri),
        many: items.len() > 1,
        ..*ctx
    };
    let blocks = items.iter().map(|i| block(i, &ctx)).collect();
    json!({"content": cap_blocks(blocks, READ_CUT_NOTE)})
}

/// A `prompts/get` result. It has no top-level `content`, so the harness
/// shows its JSON as one text block: texts count twice over.
pub fn prompt_result(result: &Value, ctx: &BlockCtx) -> Value {
    let ctx = BlockCtx {
        asked_uri: None,
        many: false,
        ..*ctx
    };
    let messages = array(result, "messages");
    let mut left = CAP_BYTES;
    let mut res = json!({});
    if let Some(d) = str_field(result, "description") {
        let d = if escaped_len(d, 2) <= left {
            d.to_string()
        } else {
            format!("{}\n{PROMPT_CUT_NOTE}", cut_prefix(d, left, 2))
        };
        left = left.saturating_sub(escaped_len(&d, 2));
        res["description"] = json!(d);
    }
    let mut out: Vec<Value> = Vec::new();
    for m in messages {
        let role = str_field(m, "role").unwrap_or("user");
        let framing = MESSAGE_OVERHEAD + escaped_len(role, 2);
        if left <= framing {
            break;
        }
        let b = block(m.get("content").unwrap_or(&Value::Null), &ctx);
        let (blocks, cut) = cap_to(vec![b], left - framing, PROMPT_CUT_NOTE, 2);
        let cost: usize = blocks
            .iter()
            .map(|b| match b["type"] == "image" {
                true => escaped_len(b["data"].as_str().unwrap_or(""), 2),
                false => escaped_len(b["text"].as_str().unwrap_or(""), 2),
            })
            .sum();
        left = left.saturating_sub(cost + framing);
        out.push(json!({"role": role, "content": blocks}));
        if cut {
            break;
        }
    }
    let dropped = messages.len() - out.len();
    if dropped > 0 {
        let note = text_block(format!("[{dropped} later messages dropped]"));
        match out.last_mut().and_then(|m| m["content"].as_array_mut()) {
            Some(c) => c.push(note),
            // Nothing fit: the note is the one message, never a silent `[]`.
            None => out.push(json!({"role": "user", "content": [note]})),
        }
    }
    res["messages"] = json!(out);
    res
}

/// Caps a list page measured as the harness holds it: its JSON inside a text
/// block. Descriptions go first, then items from the end.
pub fn cap_page(mut page: Value, key: &str) -> Value {
    let size = |p: &Value| escaped_len(&p.to_string(), 1);
    if size(&page) <= CAP_BYTES {
        return page;
    }
    if let Some(items) = page.get_mut(key).and_then(Value::as_array_mut) {
        for i in items.iter_mut().filter_map(Value::as_object_mut) {
            i.remove("description");
        }
    }
    // room for the `,"truncated":true` member that is added below
    let room = CAP_BYTES - ",\"truncated\":true".len();
    // A cursor too large for a page of its own goes before any row, so the
    // rows that fit survive.
    if let Some(cursor) = page.get("next_cursor")
        && size(&json!({ key: [], "next_cursor": cursor })) > room
        && let Some(p) = page.as_object_mut()
    {
        p.remove("next_cursor");
    }
    let mut total = size(&page);
    while total > room {
        let Some(item) = page[key].as_array_mut().and_then(Vec::pop) else {
            break;
        };
        // the item's own escaped JSON plus its comma
        total = total.saturating_sub(escaped_len(&item.to_string(), 1) + 1);
    }
    page["truncated"] = json!(true);
    page
}

/// What of a tool result beyond `content` is kept: `structuredContent` for a
/// tool with an `outputSchema` or a view, `_meta` for a tool with a view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Keep {
    pub structured: bool,
    pub meta: bool,
}

pub fn tool_result(result: &Value, ctx: &BlockCtx, keep: Keep) -> Result<Value, String> {
    let items = result
        .get("content")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    if result["isError"] == true {
        let texts: Vec<&str> = items
            .iter()
            .filter(|i| str_field(i, "type") == Some("text"))
            .filter_map(|i| str_field(i, "text"))
            .collect();
        if texts.is_empty() {
            return Err("the tool reported an error without a message".to_string());
        }
        return Err(cut_prefix(&texts.join("\n"), CAP_BYTES, 1).to_string());
    }
    let mut blocks: Vec<Value> = items.iter().map(|i| block(i, ctx)).collect();
    let as_text = blocks.is_empty();
    if as_text && let Some(sc) = result.get("structuredContent") {
        blocks.push(text_block(sc.to_string()));
    }
    let mut out = json!({"content": cap_blocks(blocks, TOOL_CUT_HINT)});
    // The result as data, and what the server put beside it, kept whole when
    // they fit, for the tools that need them: `structuredContent` is what an
    // `outputSchema` describes, and a view reads both. Data already turned
    // into the text block is not sent twice.
    let wanted = [
        ("structuredContent", keep.structured && !as_text),
        ("_meta", keep.meta),
    ];
    // Each only while the whole result still reaches the agent: the harness
    // counts `content` twice, and drops a result that grows past its limit.
    for (key, kept) in wanted {
        if kept
            && let Some(value) = result.get(key).filter(|v| v.is_object())
            && escaped_len(&value.to_string(), 1) <= CAP_BYTES
        {
            out[key] = value.clone();
            if harness_bytes(&out) > HARNESS_BYTES {
                out.as_object_mut().map(|o| o.remove(key));
            }
        }
    }
    // The harness shows the model a result's `content`, and only when that is
    // empty a render of the whole value: kept data beside an empty `content`
    // would reach the model. It then gets the render it got without them.
    let empty = out["content"].as_array().is_some_and(Vec::is_empty);
    if empty && out.as_object().is_some_and(|o| o.len() > 1) {
        out["content"] = json!([text_block(json!({"content": []}).to_string())]);
    }
    Ok(out)
}

/// The largest view handed out: views are whole HTML documents, often with
/// their scripts inline (Excalidraw's is about 450 KB).
pub const VIEW_CAP_BYTES: usize = 5 * 1024 * 1024;

/// A view (an MCP Apps `ui://` resource) as a door or page shows it: the item
/// read at `uri`, whole, with its `_meta`. Anything else is refused.
pub fn view_result(result: &Value, uri: &str) -> Result<Value, String> {
    let items = array(result, "contents");
    let item = items
        .iter()
        .find(|i| str_field(i, "uri") == Some(uri))
        .ok_or_else(|| format!("no_view: the server returned nothing at {uri}"))?;
    let mime: String = str_field(item, "mimeType")
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    if mime != crate::reconcile::VIEW_MIME {
        return Err(format!("no_view: {uri} is not an MCP Apps view"));
    }
    let text = str_field(item, "text")
        .ok_or_else(|| format!("no_view: {uri} came without its HTML as text"))?;
    if text.len() > VIEW_CAP_BYTES {
        return Err(format!(
            "no_view: {uri} is {} bytes, more than the {VIEW_CAP_BYTES} handed out",
            text.len()
        ));
    }
    let mut out = json!({"uri": uri, "mimeType": crate::reconcile::VIEW_MIME, "text": text});
    if let Some(meta) = item.get("_meta").filter(|v| v.is_object()) {
        out["_meta"] = meta.clone();
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
pub enum CallFailure {
    JsonRpc { code: i32, message: String },
    Timeout { secs: u64 },
    RateLimited { retry_after: Option<String> },
    InsufficientScope { scope: Option<String> },
    CredentialRejected { reference: String },
    NoSignIn,
    LoginRequired,
    SessionChanged,
    Unavailable { state: &'static str, for_secs: u64 },
    Transport(String),
    Rejected(String),
}

pub fn failure_text(server: &str, failure: &CallFailure) -> String {
    match failure {
        CallFailure::JsonRpc {
            code: -32602,
            message,
        } => format!("invalid_argument: {message}"),
        // The server needs a form and this connection never offered one.
        CallFailure::JsonRpc {
            code: -32021,
            message,
        } => format!(
            "MCP error -32021: {message} (forms work on a connection made with MCP 2026-07-28: an operator can reconnect `{server}` on the MCP client page to try again)"
        ),
        CallFailure::JsonRpc { code, message } => format!("MCP error {code}: {message}"),
        CallFailure::Timeout { secs } => format!(
            "no answer from {server} after {secs} s. outcome unknown: check before retrying a write"
        ),
        CallFailure::RateLimited { retry_after } => format!(
            "rate limited by {server}; retry after {}",
            retry_after.as_deref().unwrap_or("an unknown time")
        ),
        CallFailure::InsufficientScope { scope: Some(s) } => {
            format!("insufficient scope: {server} requires scope `{s}`")
        }
        CallFailure::InsufficientScope { scope: None } => {
            format!("insufficient scope: {server} refused the call")
        }
        CallFailure::CredentialRejected { reference } => {
            format!("credential rejected, an operator must fix `{reference}`")
        }
        CallFailure::NoSignIn => format!("{server} answered 401 and offers no sign-in"),
        CallFailure::LoginRequired => {
            "sign-in required, an operator must sign in on the MCP client page".to_string()
        }
        CallFailure::SessionChanged => {
            format!(
                "the sign-in of {server} changed, so the call did not run. It connects again by itself"
            )
        }
        CallFailure::Unavailable { state, for_secs } => {
            format!("`{server}` MCP unavailable (`{state}`), for {for_secs} s")
        }
        CallFailure::Transport(t) | CallFailure::Rejected(t) => {
            format!("{server} MCP request failed: {t}")
        }
    }
}

/// What the harness hands an agent at most: past it, `harness/src/call.rs`
/// replaces the whole result with a marker.
pub const HARNESS_BYTES: usize = 262_144;

/// Mirrors `harness/src/call.rs` result sizing: content and details both count.
pub(crate) fn harness_bytes(result: &Value) -> usize {
    let content = result["content"].as_array().filter(|c| !c.is_empty());
    match content {
        Some(c) => serde_json::to_vec(&(c, result)).unwrap().len(),
        None => {
            let c = json!([{"type": "text", "text": serde_json::to_string(result).unwrap()}]);
            serde_json::to_vec(&(c, result)).unwrap().len()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> BlockCtx<'static> {
        BlockCtx {
            server: "s",
            read_registered: false,
            asked_uri: None,
            many: false,
        }
    }
    fn text(t: &str) -> Value {
        json!({"type": "text", "text": t})
    }

    #[test]
    fn strip_args_drops_undeclared_underscore_keys_at_the_top_level_only() {
        let declared: BTreeSet<String> = ["query", "_keep"].map(String::from).into();
        let out = strip_args(
            json!({"_caller_worker_id": "w", "_keep": 1, "query": "x", "filter": {"_x": 1}, "extra": true}),
            &declared,
        );
        assert_eq!(
            Value::Object(out),
            json!({"_keep": 1, "query": "x", "filter": {"_x": 1}, "extra": true})
        );
        for p in [json!(null), json!("text"), json!([1]), json!(7)] {
            assert!(strip_args(p, &declared).is_empty());
        }
    }

    #[test]
    fn block_translates_each_row_of_the_table() {
        let c = ctx();
        assert_eq!(
            block(
                &json!({"type": "text", "text": "hi", "annotations": {"priority": 1}}),
                &c
            ),
            text("hi")
        );
        assert_eq!(
            block(
                &json!({"type": "image", "data": "QUJD", "mimeType": "image/png"}),
                &c
            ),
            json!({"type": "image", "mime": "image/png", "data": "QUJD"})
        );
        assert_eq!(
            block(
                &json!({"type": "audio", "data": "QUJDRA==", "mimeType": "audio/wav"}),
                &c
            ),
            text("[audio audio/wav, 8 bytes, not shown]")
        );
        assert_eq!(
            block(
                &json!({"type": "resource", "resource": {"uri": "file:///a.txt", "mimeType": "text/plain", "text": "alpha"}}),
                &c
            ),
            text("[file:///a.txt]\nalpha")
        );
        assert_eq!(
            block(
                &json!({"type": "resource", "resource": {"uri": "file:///b.dat", "blob": "QUJD"}}),
                &c
            ),
            text("[binary resource file:///b.dat, application/octet-stream, 4 bytes, not shown]")
        );
        assert_eq!(
            block(
                &json!({"type": "resource", "resource": {"uri": "file:///i.png", "mimeType": "image/png", "blob": "QUJD"}}),
                &c
            ),
            json!({"type": "image", "mime": "image/png", "data": "QUJD"})
        );
        let mystery = json!({"type": "mystery", "x": 1});
        assert_eq!(block(&mystery, &c), text(&mystery.to_string()));
        let bare = json!({"type": "image", "data": "QUJD"});
        assert_eq!(block(&bare, &c), text(&bare.to_string()));
    }

    #[test]
    fn a_read_item_gets_the_uri_line_only_when_needed() {
        let c = ctx();
        let item = json!({"uri": "file:///a.txt", "mimeType": "text/plain", "text": "alpha"});
        let asked = BlockCtx {
            asked_uri: Some("file:///a.txt"),
            ..c
        };
        assert_eq!(block(&item, &asked), text("alpha"));
        assert_eq!(
            block(
                &item,
                &BlockCtx {
                    many: true,
                    ..asked
                }
            ),
            text("[file:///a.txt]\nalpha")
        );
        assert_eq!(
            block(
                &item,
                &BlockCtx {
                    asked_uri: Some("file:///other"),
                    ..c
                }
            ),
            text("[file:///a.txt]\nalpha")
        );
    }

    #[test]
    fn resource_link_names_the_read_function_only_when_it_exists() {
        let link = json!({"type": "resource_link", "uri": "file:///a.txt", "name": "a.txt", "description": "First file"});
        assert_eq!(
            block(&link, &ctx()),
            text("a.txt: file:///a.txt\nFirst file")
        );
        assert_eq!(
            block(
                &link,
                &BlockCtx {
                    read_registered: true,
                    ..ctx()
                }
            ),
            text("a.txt: file:///a.txt\nFirst file\nread it with `mcp::s::resources::read`")
        );
    }

    #[test]
    fn cap_cuts_on_a_char_boundary() {
        let long = format!("a{}", "😀".repeat(CAP_BYTES / 4));
        let out = cap_blocks(vec![text(&long), text("dropped")], TOOL_CUT_HINT);
        assert_eq!(out.len(), 1);
        let cut = out[0]["text"].as_str().unwrap();
        assert!(cut.starts_with("a😀") && cut.ends_with(TOOL_CUT_HINT));
        assert_eq!(cut.len(), CAP_BYTES - 3 + "\n".len() + TOOL_CUT_HINT.len());
    }

    #[test]
    fn cap_keeps_what_fits_and_turns_a_large_image_into_a_note() {
        let exact = "x".repeat(CAP_BYTES);
        assert_eq!(cap_blocks(vec![text(&exact)], "n"), vec![text(&exact)]);
        let img = json!({"type": "image", "mime": "image/png", "data": "A".repeat(CAP_BYTES)});
        assert_eq!(
            cap_blocks(vec![text("ok"), img, text("after")], "n"),
            vec![
                text("ok"),
                text("[image image/png, 122880 bytes, not shown]"),
                text("after")
            ]
        );
        let out = cap_blocks(
            vec![text(&"x".repeat(CAP_BYTES + 1))],
            "resource cut at 120 KiB",
        );
        assert!(
            out[0]["text"]
                .as_str()
                .unwrap()
                .ends_with("x\nresource cut at 120 KiB")
        );
    }

    #[test]
    fn a_view_is_read_whole_with_its_meta_and_nothing_else_passes() {
        let uri = "ui://excalidraw/mcp-app.html";
        let read = json!({"contents": [{"uri": uri, "mimeType": "text/html;profile=mcp-app", "text": "<html>", "_meta": {"ui": {"csp": {"resourceDomains": ["https://esm.sh"]}}}}]});
        assert_eq!(
            view_result(&read, uri),
            Ok(
                json!({"uri": uri, "mimeType": "text/html;profile=mcp-app", "text": "<html>", "_meta": {"ui": {"csp": {"resourceDomains": ["https://esm.sh"]}}}})
            )
        );
        let big = "x".repeat(VIEW_CAP_BYTES / 2);
        let read = json!({"contents": [{"uri": uri, "mimeType": "text/html;profile=mcp-app", "text": big}]});
        assert_eq!(
            view_result(&read, uri).unwrap()["text"]
                .as_str()
                .unwrap()
                .len(),
            VIEW_CAP_BYTES / 2
        );
        let plain = json!({"contents": [{"uri": uri, "mimeType": "text/html", "text": "<html>"}]});
        assert!(view_result(&plain, uri).unwrap_err().starts_with("no_view"));
        assert!(
            view_result(&json!({"contents": []}), uri)
                .unwrap_err()
                .starts_with("no_view")
        );
        let other = json!({"contents": [{"uri": "ui://other/x.html", "mimeType": "text/html;profile=mcp-app", "text": "<html>"}]});
        assert!(view_result(&other, uri).unwrap_err().starts_with("no_view"));
        let spaced = json!({"contents": [{"uri": uri, "mimeType": "text/html; profile=MCP-APP", "text": "<html>"}]});
        assert!(view_result(&spaced, uri).is_ok());
    }

    /// What the model reads of a result, as `harness/src/call.rs` `normalize`
    /// renders it: the `content` blocks, or the whole value when there are none.
    fn model_sees(result: &Value) -> String {
        match result["content"].as_array().filter(|c| !c.is_empty()) {
            Some(blocks) => serde_json::to_string(blocks).unwrap(),
            None => serde_json::to_string(result).unwrap(),
        }
    }

    #[test]
    fn a_view_gets_the_result_meta_and_the_model_never_does() {
        let app = Keep {
            structured: true,
            meta: true,
        };
        let marker = json!({"view_only": "marker-7f3"});
        for result in [
            json!({"content": [], "_meta": marker}),
            json!({"_meta": marker}),
            json!({"content": [text("drawn")], "_meta": marker}),
            json!({"content": [], "structuredContent": {"id": "c-1"}, "_meta": marker}),
        ] {
            let out = tool_result(&result, &ctx(), app).unwrap();
            assert_eq!(out["_meta"], marker, "the view reads it: {result}");
            assert!(
                !model_sees(&out).contains("marker-7f3"),
                "{}",
                model_sees(&out)
            );
        }
        // With nothing kept beside it, an empty result reads as it always has.
        let plain = tool_result(&json!({"content": []}), &ctx(), Keep::default()).unwrap();
        assert_eq!(plain, json!({"content": []}));
        let meta_only = tool_result(&json!({"content": [], "_meta": marker}), &ctx(), app).unwrap();
        assert_eq!(
            model_sees(&meta_only),
            serde_json::to_string(&json!([text("{\"content\":[]}")])).unwrap()
        );
    }

    #[test]
    fn kept_data_never_pushes_a_result_past_what_the_harness_hands_on() {
        // A typed tool with a view that also writes its ~90 KB of data as text,
        // as MCP's spec asks: the text and the data together would be dropped.
        let data = json!({"rows": "x".repeat(90_000)});
        let result = json!({
            "content": [text(&data.to_string())],
            "structuredContent": data,
            "_meta": {"m": "y".repeat(90_000)}
        });
        let r = tool_result(
            &result,
            &ctx(),
            Keep {
                structured: true,
                meta: true,
            },
        )
        .unwrap();
        assert!(harness_bytes(&r) <= HARNESS_BYTES, "{}", harness_bytes(&r));
        assert!(r.get("content").is_some());
        // Small ones are kept whole.
        let small =
            json!({"content": [text("hi")], "structuredContent": {"a": 1}, "_meta": {"m": 2}});
        let r = tool_result(
            &small,
            &ctx(),
            Keep {
                structured: true,
                meta: true,
            },
        )
        .unwrap();
        assert_eq!(r["structuredContent"], json!({"a": 1}));
        assert_eq!(r["_meta"], json!({"m": 2}));
    }

    #[test]
    fn tool_result_is_content_with_its_data_beside_it_or_an_error() {
        let c = ctx();
        let full =
            json!({"content": [text("hi")], "structuredContent": {"a": 1}, "_meta": {"m": 2}});
        // A plain tool: content only, as before.
        assert_eq!(
            tool_result(&full, &c, Keep::default()),
            Ok(json!({"content": [text("hi")]}))
        );
        // A typed tool keeps its data; a tool with a view keeps what the server put beside it.
        let typed = Keep {
            structured: true,
            meta: false,
        };
        assert_eq!(
            tool_result(&full, &c, typed),
            Ok(json!({"content": [text("hi")], "structuredContent": {"a": 1}}))
        );
        let app = Keep {
            structured: true,
            meta: true,
        };
        assert_eq!(
            tool_result(&full, &c, app),
            Ok(json!({"content": [text("hi")], "structuredContent": {"a": 1}, "_meta": {"m": 2}}))
        );
        // Data that became the text block is not sent twice.
        assert_eq!(
            tool_result(
                &json!({"content": [], "structuredContent": {"a": 1}}),
                &c,
                typed
            ),
            Ok(json!({"content": [text("{\"a\":1}")]}))
        );
        assert_eq!(
            tool_result(&json!({}), &c, Keep::default()),
            Ok(json!({"content": []}))
        );
        assert_eq!(
            tool_result(
                &json!({"content": [text("boom"), {"type": "image", "data": "QUJD", "mimeType": "image/png"}, text("line 2")], "isError": true}),
                &c,
                Keep::default()
            ),
            Err("boom\nline 2".to_string())
        );
        assert_eq!(
            tool_result(
                &json!({"content": [], "isError": true}),
                &c,
                Keep::default()
            ),
            Err("the tool reported an error without a message".to_string())
        );
        let e = format!("a{}", "é".repeat(CAP_BYTES));
        let err = tool_result(
            &json!({"content": [text(&e)], "isError": true}),
            &c,
            Keep::default(),
        )
        .unwrap_err();
        assert_eq!(err.len(), CAP_BYTES - 1);
        let ok = tool_result(
            &json!({"content": [text(&"x".repeat(CAP_BYTES + 5))]}),
            &c,
            Keep::default(),
        )
        .unwrap();
        assert!(
            ok["content"][0]["text"]
                .as_str()
                .unwrap()
                .ends_with(TOOL_CUT_HINT)
        );
    }

    #[test]
    fn failure_texts() {
        use CallFailure::*;
        let t = |f| failure_text("linear", &f);
        assert_eq!(
            t(JsonRpc {
                code: -32602,
                message: "bad".into()
            }),
            "invalid_argument: bad"
        );
        assert_eq!(
            t(JsonRpc {
                code: -32000,
                message: "boom".into()
            }),
            "MCP error -32000: boom"
        );
        assert_eq!(
            t(Timeout { secs: 30 }),
            "no answer from linear after 30 s. outcome unknown: check before retrying a write"
        );
        assert_eq!(
            t(RateLimited {
                retry_after: Some("5".into())
            }),
            "rate limited by linear; retry after 5"
        );
        assert_eq!(
            t(RateLimited { retry_after: None }),
            "rate limited by linear; retry after an unknown time"
        );
        assert_eq!(
            t(InsufficientScope {
                scope: Some("write".into())
            }),
            "insufficient scope: linear requires scope `write`"
        );
        assert_eq!(
            t(InsufficientScope { scope: None }),
            "insufficient scope: linear refused the call"
        );
        assert_eq!(
            t(CredentialRejected {
                reference: "env:K".into()
            }),
            "credential rejected, an operator must fix `env:K`"
        );
        assert_eq!(
            t(LoginRequired),
            "sign-in required, an operator must sign in on the MCP client page"
        );
        assert_eq!(
            t(Unavailable {
                state: "unavailable",
                for_secs: 42
            }),
            "`linear` MCP unavailable (`unavailable`), for 42 s"
        );
        assert_eq!(t(Transport("eof".into())), "linear MCP request failed: eof");
        assert_eq!(
            t(Rejected("HTTP 400 Bad Request".into())),
            "linear MCP request failed: HTTP 400 Bad Request"
        );
        assert_eq!(t(NoSignIn), "linear answered 401 and offers no sign-in");
    }

    #[test]
    fn scrub_replaces_every_secret_and_a_url_in_its_normalised_form() {
        let secrets = vec![
            "tok-123".to_string(),
            "HTTP://Example.COM/mcp?k=abc".to_string(),
            String::new(),
        ];
        assert_eq!(
            scrub("Bearer tok-123, again tok-123", &secrets),
            "Bearer [redacted], again [redacted]"
        );
        assert_eq!(
            scrub(
                "error sending request for url (http://example.com/mcp?k=abc)",
                &secrets
            ),
            "error sending request for url ([redacted])"
        );
        assert_eq!(scrub("nothing here", &secrets), "nothing here");
    }

    #[test]
    fn many_small_blocks_hold_under_the_harness_measure() {
        let blocks = vec![text(&"y".repeat(60)); 2_000];
        let r = tool_result(&json!({"content": blocks}), &ctx(), Keep::default()).unwrap();
        assert!(harness_bytes(&r) <= 262_144, "{}", harness_bytes(&r));
    }

    #[test]
    fn empty_blocks_cannot_flood_the_result() {
        let r = tool_result(
            &json!({"content": vec![text(""); 10_000]}),
            &ctx(),
            Keep::default(),
        )
        .unwrap();
        assert!(harness_bytes(&r) <= 262_144, "{}", harness_bytes(&r));
    }

    #[test]
    fn image_data_is_measured_escaped() {
        let img =
            json!({"type": "image", "data": "\u{1}".repeat(120_000), "mimeType": "image/png"});
        let r = tool_result(&json!({"content": [img]}), &ctx(), Keep::default()).unwrap();
        assert_eq!(r["content"][0]["type"], "text");
        assert!(harness_bytes(&r) <= 262_144, "{}", harness_bytes(&r));
    }

    #[test]
    fn caps_hold_under_the_harness_measure() {
        let raw: String = "\"\\\n".chars().cycle().take(200_000).collect();
        let r = tool_result(&json!({"content": [text(&raw)]}), &ctx(), Keep::default()).unwrap();
        assert!(harness_bytes(&r) <= 262_144, "{}", harness_bytes(&r));
        assert!(
            r["content"][0]["text"]
                .as_str()
                .unwrap()
                .ends_with(TOOL_CUT_HINT)
        );
    }

    fn items(n: usize, name_len: usize, desc_len: usize) -> Value {
        let rows: Vec<Value> = (0..n)
            .map(|i| json!({"uri": format!("file:///{i}"), "name": "n".repeat(name_len), "description": "d".repeat(desc_len)}))
            .collect();
        json!({"resources": rows, "next_cursor": "c"})
    }
    fn msg(role: &str, t: &str) -> Value {
        json!({"role": role, "content": {"type": "text", "text": t}})
    }

    #[test]
    fn a_read_marks_the_uri_only_when_it_has_to() {
        let one = json!({"contents": [{"uri": "file:///a.txt", "mimeType": "text/plain", "text": "alpha"}]});
        assert_eq!(
            read_result(&one, "file:///a.txt", &ctx()),
            json!({"content": [text("alpha")]})
        );
        let r = read_result(&one, "file:///asked", &ctx());
        assert!(
            r["content"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("[file:///a.txt]")
        );
        let pair = json!({"contents": [{"uri": "file:///pair/1", "text": "one"}, {"uri": "file:///pair/2", "text": "two"}]});
        let r = read_result(&pair, "file:///pair", &ctx());
        let c = r["content"].as_array().unwrap();
        assert_eq!(c.len(), 2);
        let (a, b) = (
            c[0]["text"].as_str().unwrap(),
            c[1]["text"].as_str().unwrap(),
        );
        assert!(a.starts_with("[file:///pair/1]") && a.ends_with("one"));
        assert!(b.starts_with("[file:///pair/2]") && b.ends_with("two"));
    }

    #[test]
    fn a_read_over_the_cap_is_cut_with_its_own_note() {
        let big = json!({"contents": [{"uri": "file:///a", "text": "é".repeat(100_000)}]});
        let r = read_result(&big, "file:///a", &ctx());
        let t = r["content"][0]["text"].as_str().unwrap();
        assert!(t.ends_with(READ_CUT_NOTE));
        assert!(
            t.len() <= CAP_BYTES + READ_CUT_NOTE.len() + 2,
            "{}",
            t.len()
        );
    }

    #[test]
    fn a_prompt_keeps_roles_order_and_one_block_per_message() {
        let wire = json!({"description": "D", "messages": [msg("user", "hi"),
            {"role": "assistant", "content": {"type": "image", "data": "iVBORw0KGgo=", "mimeType": "image/png"}}]});
        assert_eq!(
            prompt_result(&wire, &ctx()),
            json!({"description": "D", "messages": [
            {"role": "user", "content": [text("hi")]},
            {"role": "assistant", "content": [{"type": "image", "mime": "image/png", "data": "iVBORw0KGgo="}]}]})
        );
        assert!(
            prompt_result(&json!({"messages": []}), &ctx())
                .get("description")
                .is_none()
        );
    }

    #[test]
    fn a_prompt_over_the_cap_cuts_one_block_and_drops_the_rest() {
        let t = "x".repeat(60_000);
        let roles = ["user", "assistant", "user", "assistant", "user"];
        let wire = json!({"messages": roles.iter().map(|r| msg(r, &t)).collect::<Vec<_>>()});
        let out = prompt_result(&wire, &ctx());
        let m = out["messages"].as_array().unwrap();
        assert_eq!(m.len(), 3);
        assert_eq!(m[1]["content"][0]["text"].as_str().unwrap().len(), 60_000);
        let cut = m[2]["content"][0]["text"].as_str().unwrap();
        assert!(cut.ends_with(PROMPT_CUT_NOTE) && cut.len() < 60_000);
        assert_eq!(m[2]["content"][1], text("[2 later messages dropped]"));
    }

    #[test]
    fn a_page_under_the_cap_is_untouched() {
        let p = items(3, 10, 10);
        assert_eq!(cap_page(p.clone(), "resources"), p);
    }

    #[test]
    fn a_page_over_the_cap_loses_descriptions_first() {
        let out = cap_page(items(700, 10, 200), "resources");
        let rows = out["resources"].as_array().unwrap();
        assert_eq!(rows.len(), 700);
        assert!(
            rows.iter()
                .all(|r| r.get("description").is_none() && r.get("uri").is_some())
        );
        assert_eq!(
            (&out["truncated"], &out["next_cursor"]),
            (&json!(true), &json!("c"))
        );
    }

    #[test]
    fn then_items_are_cut_from_the_end() {
        let out = cap_page(items(3000, 100, 0), "resources");
        assert!(serde_json::to_vec(&out).unwrap().len() <= CAP_BYTES);
        let rows = out["resources"].as_array().unwrap();
        assert!(!rows.is_empty() && rows.len() < 3000);
        assert_eq!(
            rows[rows.len() - 1]["uri"],
            format!("file:///{}", rows.len() - 1)
        );
        assert_eq!(out["truncated"], true);
        assert_eq!(
            cap_page(json!({"templates": []}), "templates"),
            json!({"templates": []})
        );
    }

    #[test]
    fn typed_results_hold_under_the_harness_measure() {
        let raw: String = "\"\\\n".chars().cycle().take(100_000).collect();
        let read = read_result(
            &json!({"contents": [{"uri": "file:///a", "text": raw}]}),
            "file:///a",
            &ctx(),
        );
        let prompt = prompt_result(
            &json!({"messages": [msg("user", &raw), msg("assistant", &raw)]}),
            &ctx(),
        );
        let rows: Vec<Value> = (0..3000).map(|i| json!({"uri": format!("file:///{i}"), "name": raw[..40].to_string(), "description": raw[..60].to_string()})).collect();
        let page = cap_page(json!({"resources": rows}), "resources");
        let empties =
            json!({"messages": (0..5_000).map(|_| msg("assistant", "")).collect::<Vec<_>>()});
        let flood = prompt_result(&empties, &ctx());
        let long_desc = prompt_result(
            &json!({"description": raw.repeat(2), "messages": [msg("user", "hi")]}),
            &ctx(),
        );
        let cursor = cap_page(
            json!({"resources": [{"uri": "file:///a", "name": "a"}], "next_cursor": raw.repeat(2)}),
            "resources",
        );
        // A description that takes the whole budget still says what it dropped.
        assert_eq!(
            long_desc["messages"],
            json!([{"role": "user", "content": [text("[1 later messages dropped]")]}])
        );
        for r in [read, prompt, page, flood, long_desc, cursor] {
            assert!(harness_bytes(&r) <= 262_144, "{}", harness_bytes(&r));
        }
    }

    #[test]
    fn a_prompt_with_no_room_for_a_message_says_so() {
        let wire = json!({"messages": [msg(&"r".repeat(CAP_BYTES), "hi"), msg("user", "x")]});
        let out = prompt_result(&wire, &ctx());
        assert_eq!(
            out["messages"],
            json!([{"role": "user", "content": [text("[2 later messages dropped]")]}])
        );
    }

    #[test]
    fn an_oversized_cursor_goes_before_any_row() {
        let rows: Vec<Value> = (0..100)
            .map(|i| json!({"uri": format!("file:///{i}"), "name": "n"}))
            .collect();
        let page = json!({"resources": rows, "next_cursor": "c".repeat(200_000)});
        let out = cap_page(page, "resources");
        assert_eq!(out["resources"].as_array().unwrap().len(), 100);
        assert!(out.get("next_cursor").is_none());
        assert_eq!(out["truncated"], true);
        assert!(harness_bytes(&out) <= 262_144, "{}", harness_bytes(&out));
    }
}
