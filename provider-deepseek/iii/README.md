# provider-deepseek in iii

The same functions, with the same fields, errors and limits, as the worker in Rust beside it. It keeps the registration token
in `state` at the same place, so it can take its place.

`http.iii`, `chat.iii`, `salvage.iii`, `reading.iii`, `line.iii`, `rows.iii`, `router.iii` and `counting.iii` are copies from
`provider-openai/iii/src`. Change them there. What is this provider's own is in the other files.

## What differs

- `PROVIDER_DEEPSEEK_HOSTS` can name the machines it may reach. Without it every one is allowed, as before.
- Redirects are not followed.

## Not there yet

- `count_tokens` looks at what it gets, and then says `router/no_token_counter`: DeepSeek's vocabulary can not be read yet. It gives
  no estimate.
