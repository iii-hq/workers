# Files for every provider that speaks OpenAI chat completions

Ready, checked and tested. Copy them unchanged from `/home/user/wfx/provider-openai/iii/src`:
`http.iii`, `chat.iii`, `salvage.iii`, `reading.iii`, `line.iii`, `rows.iii`, `router.iii`, `counting.iii`.

Your own `provider.iii` must have (see the one of provider-openai):
- `resource Machines = tls(env "PROVIDER_<NAME>_HOSTS", "*")` and `PlainMachines = tcp(..)`
- `PROVIDER` (the id), `API`, `KEY_NAME`, `own_key()`
- `ways(): Ways` (every field is described in `reading.iii`: thinking fields, order of the parts, usage paths, ping)
- `headers_for(a)`, `declaration()`, `start()`, `kind_of_error(status, body)` (with `kind_from`)
- `own_event(mut a, chunk): Frame[]?` gives `None`; `limit_reached(model, status, body): Frame?` gives `None`; `other_try(mut q, status, body): Bool` gives `false`, or `without_priority(..)` for a fast tier

And an export `refresh_models`. Your own `stream` (its function text is yours) calls `begin`/`finish`, `access_for`, `asking`,
`relay` and `conclude`: see `stream.iii` of provider-openai. `rows_of` finds results anywhere (openai, zai, xai, llamacpp, sarvam,
opencode-go), `rows_in_turn` pairs them in place (kimi, openrouter, github-copilot). `json_of(text)` instead of `text.json()`:
the library's takes text that is no JSON, and then the call stops.

`waits_for_ever` in `ways()` is for providers whose original has no limit on silence (kimi, openrouter); the others say `false`.
