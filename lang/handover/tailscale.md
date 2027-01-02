# Gaps met by `tailscale`

2. A default for a field of a record: `type ApiConfig = { tailnet: String = "-" }`. Meanwhile: optional fields, and the defaults are
   filled in by `api_settings`.
3. A rule for a list: `paths: String[] where it.len() >= 1`, as `minItems` in the schema. Meanwhile: the function checks it.
4. `f({})` is read as a call with a block behind it, and the message says that the argument is missing. `f(T {})` works.
5. Settings that stand under a name of their own in what is stored (`{ "tailscale": { .. } }`): `also` at the top of a `config`.

Needed of shell: output as base64 in `shell::program::run`. Bytes that are no UTF-8 arrive changed.
