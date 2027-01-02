See `codex.md`: the same.

Needed of `session-manager`: nothing new. It is optional: a code `function_not_found` of `session::ensure` means that it is not there.
`src/http.iii` is a copy of the one in provider-openai, with an answer to HEAD added. A shared HTTP client would spare it.
