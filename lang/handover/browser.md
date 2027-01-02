# browser

## The language

1. **A wait that another call ends.** A command on the socket waits for the message with its number, which the reading call brings.
   Smallest example: `const a = promise("x").wait(30000)` here, and `promise("x").give(json)` in another call.
   Meanwhile: a turn that is taken twice, with a loop that looks every 50 ms who waited long enough (`wait_for`, `bring`, `watch_waits` in `src/devtools.iii`).
2. **Any port of one machine.** `tcp("127.0.0.1:*")` is refused. Chromium chooses its port itself.
   Meanwhile: `tcp(env "III_BROWSER_CDP_HOSTS", "*")`, and `open_line` refuses another host for the worker's own browser.
3. **A WebSocket client in the library.** `src/sockets.iii` is one more copy of what `slack` has.
4. **A free port of this machine** for `lightpanda serve` and `obscura serve`. Meanwhile: a random one on which nobody answers.
5. **Time in a test that uses the real network** (`III_TEST_REAL`) is still the made-up one, so waits for a real program end too early. For a trial, the step of the watch loop had to be 1 ms.
6. **Defaults in a record type.** The settings under `scrapling` are optional fields, and their schema does not show the defaults.
7. `Json.and`, named in the brief, does not exist. `over` does it.

8. Done: `p.places(text)` is there and `regex` uses it. `bin/iiic` of 04:03 does not have it yet, `iiic/target/release/iiic` does. Still wanted: why a pattern is wrong (`pattern()` gives only None).
9. **The compiler overflows its stack** at an enum with a field that is an option of itself: `enum E { Op { from: E? }, Nil }` with `fn f(e: E): Int throws Never = e ?> { Op { from } => from ?> { Some(x) => f(x), None => 0 }, Nil => 1 }`. A larger stack does not help. A list (`E[]`) is fine.
   Meanwhile: `Steps { from: XExpr[] }` in `src/xpath.iii`.
10. **An HTTP client that dials an address which was checked before**, with redirects by hand. Meanwhile `src/wire.iii`, `web_urls.iii`, `addresses.iii` and `names.iii` are copies of what `web` has.
11. **A browser's TLS and HTTP/2 fingerprint** (`impersonate` of `fetch` and `stealthy-fetch`; the original has curl-impersonate for it). Nothing stands for it yet.
12. **WebRTC** for `stream::*`. Nothing stands for it yet.
13. **Encodings of several bytes**: Shift_JIS, GBK, GB18030, Big5, EUC-JP, EUC-KR, ISO-2022-JP, for pages that are not UTF-8. `decoded_body` in `src/charsets.iii` throws.
14. **A map in the order of its writing.** `Map<String, String>` from a caller comes sorted by key, so query parameters, form fields and cookies change their order, and so do the attributes that `adaptive` compares.
15. **`"${e}"` of a NetError** is only its name; the reason has to be matched out of `Unreachable { why }` and `Disconnected { why }`.
16. **`Enum::Variant` in a pattern** is refused, though it works in an expression, so two enums can not share a name of a variant.
17. `gunzip` reads one member only; a `.gz` may have several (RFC 1952).

## Needed of shell

- `shell::program::open`, `stop` as the brief says. They are not in `shell.functions.json`. Chromium writes its address on stderr.
- `shell::exec` must let `uname`, `cat`, `readlink`, `ps`, `kill`, `rm`, `sh` and the browser's `--version` run.
- `shell::program::write { program_id, access_key, data, end }`, for the pictures that go into `ffmpeg`.
- Programs that the installs, recordings and `render-html` start: `curl`, `unzip` or `ditto`, `tar`, `ffmpeg`, `setsid`, `sh`.

## Needed of image-resize

- `image_resize::resize` cuts only around the middle. `screenshot-url` needs a cut at a place (`x`, `y`, `width`, `height`). Meanwhile Chromium draws each tile.

## Looks like a fault in the original

- `browser::evaluate` answers a Rust debug dump when the script throws, and `browser::execute` only `Uncaught`.
- The schema of `dynamic-fetch` and `stealthy-fetch` calls `cookies` an object, but the code takes only a list.
- `capture_xhr` always fails with "Object of type Response is not JSON serializable" once an answer matches.
