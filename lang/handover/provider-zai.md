# provider-zai

## Counting tokens: a vocabulary from Hugging Face
What for: `provider::zai::count_tokens`, which the original answers with GLM's own `tokenizer.json`. It loads the file once and
keeps it in `~/.iii/tokenizers`, or where `III_TOKENIZER_CACHE_DIR` says.
Needed: `text.tokens(vocabulary: File): Int` for such a file (BPE, with its added tokens and its way to split), as the
`tokenizers` crate does `encode(text, false)`. The prompt is then made from the rows by the provider's template (`provider-zai/src/count_tokens.rs`): that
is iii to write when the vocabulary is there.
Meanwhile: `tokens_of` in `src/count.iii` says `router/no_token_counter`.

Something in the original, kept as it is: GLM-5.3 always thinks and takes only `thinking: enabled`. With the level `off` the
worker knows that and sends `enabled` at `low`, but without any level it sends `disabled`.
