# web, in iii

The `web` worker written in iii: `web::fetch`, the guidance for agents, and the page of the ADE.

Each address is checked as before, for the first URL and for every redirect: all addresses of a name, IPv6 forms that carry an
IPv4 address, and short or octal forms of an IP. The address that was checked is the one that is dialed.

## What differs

- No proxy of the environment is used (`HTTPS_PROXY` and its like). A proxy looks a name up again, so the check of its address
  would mean nothing. The Rust worker goes through one.
- Names are looked up in `/etc/hosts` and at the name servers of `/etc/resolv.conf`, over TCP. The search list of that file
  is not read, so a name has to be whole. Where a name can not be looked up, the answer is `blocked_host`, as before.
- HTTP/1.1 only.
- A request with a field of a wrong type, or without `url`, fails with the code `invalid_payload`. The Rust worker answers
  `{ ok: false, error: "invalid_payload" }`, and so does this one for all else that is wrong with a request.
- `parse_error` and the messages of `transport_error` have other words.
- One reader of HTML does all, as browsers do. In the Rust worker the text, the filters, the links and the media come from
  another reader that is not as careful. So here `&amp;` in text and in links is `&`, tags in capitals count as in small letters, and
  after `<br/>` or an `<li>` that is not closed the page goes on as it should.
- Markdown of formatting that is closed in a wrong order, and of pages in old HTML without a doctype, can differ.
- The guidance is added by a call of `web::inject-guidance` at each step. The Rust worker leaves its text with the harness.
  While `inject_guidance` is off, that function changes nothing.
- The settings are read by the runtime of iii, so there is no `web::on-config-change`.

## What is not there

- The mark in the baggage of a call to the page reader (`iii.web.page_reader`). A reader that asks `web::fetch` from its own worker, or
  one call away from it, is still seen by its name. From further away, or through a queue, it would be asked again.
- `--config <file>`, which seeds the settings, and `--manifest`.
