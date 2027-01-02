//! What the field of a JSON line is about, read from its key: whether its value says what happened
//! (a word of the sentence), which one or how much it was (left in the line), or can't be told.

/// What a key says of its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// A status, a code, a cause: part of the sentence, always.
    Why,
    /// What was done, and by what part of the program: read as any text is.
    What,
    /// The part of the program or the thing it was about, by its name (`host`, `key`, `url`): a
    /// value, told in the sentence, so a new one is seen.
    Named,
    /// Which one of many, who, when, how much, or what a visitor wrote.
    Which,
    /// Nothing under it is said: what a visitor sent, and what every line has.
    Nothing,
    /// A key this worker doesn't know.
    Unknown,
}

/// How it went, and why.
const WHY: &[&str] = &[
    "cause",
    "causes",
    "class",
    "closecode",
    "code",
    "codes",
    "conclusion",
    "condition",
    "detail",
    "details",
    "err",
    "errcode",
    "errno",
    "error",
    "errorcode",
    "errors",
    "exception",
    "exit",
    "exitcode",
    "exitstatus",
    "failed",
    "failure",
    "failures",
    "fault",
    "grpc",
    "health",
    "healthy",
    "hresult",
    "httpstatus",
    "kind",
    "ok",
    "oserror",
    "outcome",
    "problem",
    "rc",
    "rcode",
    "reason",
    "reasons",
    "responsecode",
    "result",
    "resultcode",
    "ret",
    "retcode",
    "returncode",
    "retval",
    "sig",
    "signal",
    "sqlcode",
    "sqlstate",
    "status",
    "statuscode",
    "subcode",
    "succeeded",
    "success",
    "successful",
    "type",
    "verdict",
    "why",
    "winerror",
];

/// What the program was doing.
const WHAT: &[&str] = &[
    "action",
    "component",
    "event",
    "job",
    "method",
    "module",
    "op",
    "operation",
    "phase",
    "queue",
    "stage",
    "state",
    "step",
    "topic",
];

/// Which part or which thing, by its name.
const NAMED: &[&str] = &[
    "column",
    "dir",
    "directory",
    "file",
    "folder",
    "from",
    "function",
    "host",
    "hostname",
    "href",
    "index",
    "path",
    "port",
    "region",
    "target",
    "to",
    "uri",
    "url",
    "version",
    "zone",
];

/// `queueName` and `name` alone name a part; `customerName` says who. So does `key`: `configKey`,
/// not `apiKey`.
const NAME_OF: &[&str] = &[
    "bucket",
    "class",
    "command",
    "component",
    "config",
    "container",
    "database",
    "db",
    "env",
    "event",
    "feature",
    "field",
    "file",
    "flag",
    "function",
    "host",
    "image",
    "job",
    "method",
    "module",
    "package",
    "plugin",
    "queue",
    "schema",
    "server",
    "service",
    "setting",
    "stage",
    "step",
    "stream",
    "table",
    "task",
    "topic",
    "variable",
    "worker",
];

/// Which one, who, when, how much, what somebody wrote, and where in the code.
const WHICH: &[&str] = &[
    "addr",
    "address",
    "age",
    "agent",
    "ago",
    "amount",
    "args",
    "argv",
    "at",
    "attempt",
    "attempts",
    "author",
    "backoff",
    "barcode",
    "body",
    "browser",
    "bytes",
    "caller",
    "capacity",
    "city",
    "client",
    "comment",
    "commit",
    "concurrency",
    "content",
    "cookie",
    "correlation",
    "count",
    "country",
    "cpu",
    "created",
    "customer",
    "data",
    "date",
    "day",
    "days",
    "delay",
    "depth",
    "description",
    "device",
    "digest",
    "district",
    "duration",
    "elapsed",
    "email",
    "end",
    "ended",
    "epoch",
    "etag",
    "expires",
    "filename",
    "fingerprint",
    "finished",
    "func",
    "funcname",
    "gb",
    "guid",
    "hash",
    "heap",
    "height",
    "hour",
    "hours",
    "html",
    "id",
    "ids",
    "input",
    "interval",
    "ip",
    "kb",
    "lag",
    "lang",
    "language",
    "lat",
    "latency",
    "latitude",
    "len",
    "length",
    "limit",
    "line",
    "lineno",
    "link",
    "lng",
    "load",
    "locale",
    "logger",
    "lon",
    "longitude",
    "max",
    "mb",
    "memory",
    "min",
    "minutes",
    "ms",
    "n",
    "nonce",
    "note",
    "notes",
    "num",
    "number",
    "offset",
    "os",
    "owner",
    "parameters",
    "params",
    "parent",
    "password",
    "pathname",
    "payload",
    "percent",
    "phone",
    "platform",
    "position",
    "progress",
    "prompt",
    "q",
    "qty",
    "quantity",
    "query",
    "rate",
    "ratio",
    "raw",
    "recipient",
    "ref",
    "referer",
    "referrer",
    "remaining",
    "retries",
    "retry",
    "rss",
    "score",
    "search",
    "sec",
    "seconds",
    "secret",
    "secs",
    "sender",
    "seq",
    "sequence",
    "sha",
    "signature",
    "size",
    "sku",
    "slug",
    "span",
    "sql",
    "stack",
    "stacktrace",
    "start",
    "started",
    "statement",
    "street",
    "subject",
    "sum",
    "temperature",
    "term",
    "text",
    "thread",
    "time",
    "timeout",
    "timezone",
    "title",
    "token",
    "took",
    "total",
    "trace",
    "tries",
    "ttl",
    "tz",
    "ua",
    "uid",
    "updated",
    "uptime",
    "user",
    "username",
    "uuid",
    "weight",
    "width",
];

/// When, where from and how loud: every line has them.
const ENVELOPE: &[&str] = &[
    "@i",
    "@l",
    "@m",
    "@mt",
    "@t",
    "@timestamp",
    "@version",
    "app",
    "container",
    "date",
    "datetime",
    "dd",
    "env",
    "environment",
    "hostname",
    "level",
    "levelname",
    "levelno",
    "logger",
    "loglevel",
    "lvl",
    "msecs",
    "namespace",
    "node",
    "otel",
    "pid",
    "pod",
    "process",
    "processname",
    "relativecreated",
    "service",
    "severity",
    "taskname",
    "threadname",
    "time",
    "timestamp",
    "ts",
    "v",
];

/// What came with a request, or in who asked: a visitor chose it.
const GIVEN: &[&str] = &[
    "auth",
    "cookies",
    "headers",
    "rawheaders",
    "session",
    "user",
];

/// The lists are sorted.
fn has(list: &[&str], word: &str) -> bool {
    list.binary_search(&word).is_ok()
}

/// The words of a key, in small letters: `upstreamStatus` and `upstream_status` are two each. At
/// most the last four.
fn words(key: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut last = ' ';
    for c in key.chars().take(120) {
        if !c.is_alphanumeric() && c != '@' {
            last = ' ';
            continue;
        }
        let begins = last == ' ' || c.is_uppercase() && !last.is_uppercase();
        if begins {
            out.push(String::new());
        }
        if let Some(word) = out.last_mut() {
            word.extend(c.to_lowercase());
        }
        last = c;
    }
    out.split_off(out.len().saturating_sub(4))
}

/// `upstream`, `gatewayResponse`: a number of three digits under it is a status.
pub fn answers(key: &str) -> bool {
    let words = words(key);
    words.last().is_some_and(|w| super::words::before_status(w))
}

/// What the value under `key` is about. `path` is what it stands in, outermost first.
pub fn about(path: &[&str], key: &str) -> About {
    let whole = key.to_lowercase();
    let deep = !path.is_empty();
    let under = |names: [&str; 2]| {
        path.last()
            .is_some_and(|p| names.iter().any(|n| p.eq_ignore_ascii_case(n)))
    };
    // What was answered has its `grpc-status` there.
    if whole == "headers" && under(["res", "response"]) {
        return About::Which;
    }
    if !deep && has(ENVELOPE, &whole) || has(GIVEN, &whole) {
        return About::Nothing;
    }
    let asked = under(["req", "request"]);
    if asked && matches!(whole.as_str(), "body" | "query" | "params" | "raw") {
        return About::Nothing;
    }
    let words = words(key);
    let Some(last) = words.last().map(String::as_str) else {
        return About::Unknown;
    };
    let before = words.len().checked_sub(2).map_or("", |i| words[i].as_str());
    // `country_code`, `couponCode`; `contentType`.
    if last == "code"
        && (super::words::code_of_a_thing(before) || matches!(before, "language" | "color"))
        || last == "type" && matches!(before, "content" | "mime" | "media" | "device")
    {
        return About::Which;
    }
    let failure = path.iter().any(|p| {
        matches!(
            p.to_lowercase().as_str(),
            "err" | "error" | "exception" | "cause"
        )
    });
    // An error names what it is about: the column, the constraint, SQL Server's own `number`.
    if failure
        && matches!(
            last,
            "argument"
                | "column"
                | "constraint"
                | "description"
                | "field"
                | "fields"
                | "name"
                | "number"
                | "param"
                | "parameter"
                | "property"
                | "table"
                | "target"
                | "text"
                | "title"
        )
    {
        return About::Why;
    }
    // `errorMessage`, `failureText`, `cause.message`.
    if matches!(last, "message" | "msg") {
        return if deep || matches!(before, "error" | "failure" | "exception" | "err") {
            About::Why
        } else {
            About::Unknown
        };
    }
    // `statusText`, `error_description`.
    if matches!(before, "status" | "error" | "failure")
        && matches!(last, "text" | "title" | "description" | "name")
    {
        return About::Why;
    }
    // `sqlState`, `sql_state`.
    if has(WHY, last) || last == "state" && before == "sql" {
        About::Why
    } else if has(WHAT, last) {
        About::What
    } else if has(NAMED, last)
        || matches!(last, "name" | "key") && (words.len() == 1 || has(NAME_OF, before))
    {
        About::Named
    } else if has(WHICH, last) || super::words::thing(last) || super::words::names_one(key) {
        About::Which
    } else if matches!(before, "status" | "error" | "exit") {
        // `status_text`, `error_class`.
        About::Why
    } else {
        About::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_are_sorted_for_the_search() {
        for list in [WHY, WHAT, NAMED, NAME_OF, WHICH, ENVELOPE, GIVEN] {
            assert!(list.windows(2).all(|w| w[0] < w[1]), "{list:?}");
        }
    }

    #[test]
    fn a_key_says_what_its_value_is_about() {
        for key in [
            "status",
            "httpStatus",
            "upstream_status",
            "status_code",
            "exitCode",
            "errno",
            "signal",
            "sqlState",
            "grpc_code",
            "rc",
            "ok",
            "success",
            "outcome",
            "error_type",
            "errorMessage",
            "http.response.status_code",
            "failureReason",
            "statusText",
        ] {
            assert_eq!(about(&[], key), About::Why, "{key}");
        }
        for key in [
            "orderId",
            "order_id",
            "parcel",
            "orders",
            "duration_ms",
            "responseTime",
            "city",
            "customerName",
            "country_code",
            "couponCode",
            "contentType",
            "q",
            "note",
            "bytes",
            "startedAt",
            "apiKey",
            "error_id",
            "error_count",
        ] {
            assert_eq!(about(&[], key), About::Which, "{key}");
        }
        for key in [
            "host",
            "url",
            "name",
            "key",
            "queueName",
            "config_key",
            "dbHost",
            "to",
        ] {
            assert_eq!(about(&[], key), About::Named, "{key}");
        }
        for key in ["time", "level", "hostname", "pid", "headers", "@timestamp"] {
            assert_eq!(about(&[], key), About::Nothing, "{key}");
        }
        for key in ["whatever", "", "日本", "gate"] {
            assert_eq!(about(&[], key), About::Unknown, "{key}");
        }
        assert_eq!(about(&["err"], "name"), About::Why);
        assert_eq!(about(&["err", "cause"], "message"), About::Why);
        assert_eq!(about(&["req"], "query"), About::Nothing);
        assert_eq!(about(&["req"], "headers"), About::Nothing);
        assert_eq!(about(&["res"], "headers"), About::Which);
        assert_eq!(about(&["event"], "level"), About::Unknown);
    }
}
