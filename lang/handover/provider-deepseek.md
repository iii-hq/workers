# provider-deepseek

## Counting tokens: a vocabulary from Hugging Face
What for: `provider::deepseek::count_tokens`, which the original answers with DeepSeek's own `tokenizer.json`. It loads the file once and
keeps it in `~/.iii/tokenizers`, or where `III_TOKENIZER_CACHE_DIR` says.
Needed: `text.tokens(vocabulary: File): Int` for such a file (BPE, with its added tokens and its way to split), as the
`tokenizers` crate does `encode(text, false)`. The prompt is then made from the rows by the provider's template (`llm_router::provider_scaffold::deepseek_v41`): that
is iii to write when the vocabulary is there.
Meanwhile: `tokens_of` in `src/count.iii` says `router/no_token_counter`.
