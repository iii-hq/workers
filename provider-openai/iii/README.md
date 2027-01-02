# provider-openai in iii

The same functions, with the same fields, errors and limits, as the worker in Rust beside it. It keeps the registration token
in `state` at the same place, so it can take its place.

## Files that other providers copy

Chat completions are spoken by many. These files take all that is a provider's own from its `provider.iii`, and are copied
unchanged: `http.iii`, `chat.iii`, `salvage.iii`, `reading.iii`, `line.iii`, `rows.iii`, `router.iii`, `counting.iii`.
Change them here, and copy them again. `sockets.iii` is the one of `provider-elevenlabs`.

## What differs

- `PROVIDER_OPENAI_HOSTS` can name the machines it may reach. Without it every one is allowed, as before.
- Redirects are not followed.
- Pictures are in `data/provider-openai/images` of `III_COMPOSE_DIR`, and the worker may reach the whole folder of that project.
- The size of a picture is read from its first bytes. The rest of it is not looked at.
- A path of `image::read` that is outside of the folder is refused as such, whether there is a file or not.
- `talk` names its two streams as records, without `x-iii-stream` in the schema. Who reads the voice slowly holds the talk back,
  and the talk ends when one message takes more than ten seconds.

## Not there yet

- `count_tokens` counts only through OpenAI's own route. On a Chat Completions endpoint, or when that route fails, it says
  `provider/not_supported`: the vocabularies for a count here are missing. It gives no estimate.
- A preview of a picture. `image::read` without `variant: "full"` says `provider/bad_image`, so the card in the console shows no
  picture, and `inline: "preview"` says in its line that there is none.
