# provider-sarvam

## Counting tokens: a vocabulary from Hugging Face
What for: `provider::sarvam::count_tokens`.
Needed: the same as in `provider-deepseek.md`, for `tokenizer.json` of `sarvamai/sarvam-30b` and `sarvamai/sarvam-m`, and
o200k_base as in `provider-openai.md` for the other ids. The original waits at most 10 seconds for a file that is not there yet.
Meanwhile: the prompt is rendered, and then `tokens_of` in `src/count.iii` says `provider/not_supported`.
