# What judge-laya needs of the language

The model runs through llama.cpp in the same process (`crates/llama-native`). iii can not call a C library. In the meantime
`load_models` and `forward` in `src/llama.iii` throw, and the worker answers `provider_unavailable`.

Smallest example of what would do:
```iii
resource Brain = llama(env "III_LAYA_GGUF", threads: 8, gpu_layers: None, context: 16384)
const ids = Brain.tokens("Context:")
const scores = Brain.encode(rows)
```
Needed of it:
- open a GGUF without blocking other calls, say on which device it runs, and close it;
- text to token ids without special tokens (from `tokenizer.json`), and the ids of the special ones;
- one pass over several rows without a KV cache, with a decision order for each token, which gives the values at chosen places;
- the class of a character (letter, number, upper case, combining mark) for `auto_route`, if regular expressions do not do;
- reading `safetensors` and writing a GGUF, or a published GGUF;
- an end to a pass when its call is over, between two batches;
- a download from the Hugging Face Hub of several GB straight to a file, which goes on where it stopped, into the cache that
  `HF_HOME` names.
