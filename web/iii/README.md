# web, in iii

The `web` worker written in iii: `web::fetch`, the guidance for agents, and the page of the ADE.

Each address is checked as before, for the first URL and for every redirect: all addresses of a name, IPv6 forms that carry an
IPv4 address, and short or octal forms of an IP. The address that was checked is the one that is dialed.

## What differs

- Requests go out through `http-client`, which looks at every address of a host and then dials one of these. What is
  refused is told by who is at the address (`private`, `this_machine`, `special`), and not by the name of its block.
- No proxy of the environment is used (`HTTPS_PROXY` and its like). A proxy looks a name up again, so the check of its address
  would mean nothing. The Rust worker goes through one.
- HTTP/1.1 only.
- A request with a field of a wrong type, or without `url`, fails with the code `invalid_payload`. The Rust worker answers
  `{ ok: false, error: "invalid_payload" }`, and so does this one for all else that is wrong with a request.
- `parse_error` and the messages of `transport_error` have other words.
- One reader of HTML does all, as browsers do. In the Rust worker the text, the filters, the links and the media come from
  another reader that is not as careful. So here `&amp;` in text and in links is `&`, tags in capitals count as in small letters, and
  after `<br/>` or an `<li>` that is not closed the page goes on as it should.
- Markdown of formatting that is closed in a wrong order, and of pages in old HTML without a doctype, can differ.
- The settings are read by the runtime of iii, so there is no `web::on-config-change`.

## Compared

`scripts/beside/calls.py web` asks this worker and the Rust one the same things, on a site and with a page reader of
`tests/`.

## What is not there

- `--manifest`.
