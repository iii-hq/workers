# What judge-clef needs of the language

The model runs through llama.cpp in the same process (`crates/llama-native`). iii can not call a C library. In the meantime
`load_models` and `forward` in `src/llama.iii` throw, and the worker answers `provider_unavailable`.

Smallest example of what would do:
```iii
resource Brain = llama(env "III_CLEF_CHECKPOINT_DIR", threads: 8, gpu_layers: None, context: 16384)
const ids = Brain.tokens("Context:")
const scores = Brain.decide(ids, orders: orders)
```
Needed of it:
- open a GGUF without blocking other calls, say on which device it runs, and close it;
- text to token ids without special tokens (the original uses `tokenizer.json`);
- one pass of the `clef` architecture with a decision order for each token, which gives a score for each option;
- an end to a pass when its call is over, between two batches;
- a download from the Hugging Face Hub of several GB straight to a file, which goes on where it stopped, into the cache that
  `HF_HOME` names.
