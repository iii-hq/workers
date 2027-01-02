# provider-openai

## `String.json()` takes text that is no JSON (a fault in the compiler or its library, and the most important one here)
What for: error bodies of a gateway (`<html>..`), and arguments that a model wrote wrongly.
`"busy".json()`, `"<html>".json()`, `"{a:1}".json()`, `"{\"a\":tru}".json()` and `"{\"a\":1,}".json()` give `Some`, and the
first look into it stops the call with `trap: this JSON can not be read`. `learn` promises None.

    test "none" { expect "<html>".json() == None }

Meanwhile: `json_of` in `src/salvage.iii` looks at the text first. `provider-anthropic/iii` uses `json()` at the same places
(error bodies, `arguments_of`) and has the fault.

## Counting tokens: the vocabularies of tiktoken
What for: `provider::openai::count_tokens` on a Chat Completions endpoint, and when OpenAI's own route fails.
Needed: `"text".tokens("o200k_base"): Int` and `"cl100k_base"` (as `tiktoken-rs` counts with `encode_ordinary`).
Meanwhile: `tokens_of` in `src/count.iii` says `provider/not_supported`.

## Pictures made smaller
What for: `image::read` (its default, and the card in the console) and `inline: "preview"`.
Needed: `bytes.picture(): Picture?` for PNG, JPEG and WebP; `p.width`, `p.height`; `p.fit(512, 512)`; `p.over_white()`;
`p.jpeg(quality: 80): Bytes`. It tries edges of 512, 384 and 256 with qualities 80, 65, 50 and 35 until 80 KB are enough.
Meanwhile: `preview_of` in `src/image.iii` says that it can not.

## Streams of bytes beside texts
The same as point 5 of `http.md`. `talk` opens the engine's channels itself, with `sockets.iii`, and its two arguments are
records without the mark of a stream in the schema.

## Smaller ones
- A field whose name is a word of the language: `{ "for": String? }` in a type. `talk.iii` takes `for` from the JSON.
- A resource inside of a folder from the environment: `folder(env "III_COMPOSE_DIR", ".", "data/provider-openai/images")`. Now the
  whole project is open to the worker.
- WebSocket in the library: three workers carry 175 lines of it each.
