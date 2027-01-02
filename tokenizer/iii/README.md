# tokenizer

Counts the tokens of texts on this machine, with the vocabulary of a family of models.

- `count`: the tokens of each text. `o200k` is the vocabulary of GPT since gpt-4o, and `cl100k` that of gpt-4 and gpt-3.5

The count is the one of OpenAI's tiktoken. `<|endoftext|>` and the like are ordinary text here, as in a prompt. What a service
puts around the texts of a prompt is not in it: `provider-base::gpt_tokens` knows that.

The vocabularies are in the program. Each is read when it is first asked for, and stays in memory from then on.

## Tests

    iiic test .

`provider-base/iii/tests/rust/tests/tokens.rs` compares it with tiktoken on about three thousand texts.

## Where the vocabularies are from

`vocabularies/` has the tokens of `o200k_base` and `cl100k_base` from OpenAI's [tiktoken](https://github.com/openai/tiktoken)
(MIT License), one on each line in the order of their ranks, with each byte as a letter that can be seen.
