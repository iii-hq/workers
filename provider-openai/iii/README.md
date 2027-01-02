# provider-openai in iii

The functions of the worker in Rust beside it, with the same fields, errors, limits and registration token, so it can take its
place. What all providers share is in [`provider-base`](../../provider-base/iii), which it calls. What is here is this
provider's own: its models and prices, its words for a level of thinking, live
talk, pictures, vectors, and its page in the console.

The integration tests of the Rust worker run against this one, and with them `openai_talks.rs`, for talk, pictures and vectors:
see `provider-base/iii/tests/rust`.

## What differs

- It connects to nothing itself. `HTTP_CLIENT_REACHES` of `http-client` can name the machines that all providers may reach.
- Redirects are not followed, and the service is asked with HTTP/1.1.
- Pictures are in `data/provider-openai/images` of `III_COMPOSE_DIR`, and the worker may reach the whole folder of that project.
- `image-resize` makes the previews of pictures. Without it, `inline: "preview"` says in its line that there is none.
- The size of a picture is read from its first bytes. The rest of it is not looked at.
- A path of `image::read` that is outside of the folder is refused as such, whether there is a file or not.

## Not there yet

- `count_tokens` counts only through OpenAI's own route. On a Chat Completions endpoint, or when that route fails, it says
  so: the vocabularies for a count here are missing. It gives no estimate.
