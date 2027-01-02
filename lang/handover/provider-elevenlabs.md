# Gaps found with provider-elevenlabs

## 1. A stream of plain bytes, with a time limit, that can be given up (blocks `transcribe_live`)

`audio` is an engine stream of raw PCM. Three things are missing:

- `Stream<Bytes>` expects JSON with base64 in each line. Here each frame is the bytes as they are. `Stream<String>` takes them,
  but reads a frame that starts with the byte `0x22` as JSON, and PCM can start with any byte.
- A read that does not wait for ever: `audio.next(within: 20)`. The function also has to hear the WebSocket, its deadlines and
  the reader of `partials`. A `for` over the stream holds all of that up, and the stream cannot go to a task
  ("a task runs beside this, and the stream has one reader").
- The end by an abort as something to `catch`. Today it stops the call with `stream_failed`; the original answers
  `provider/cancelled: the sound was given up`.

What would do: `fn Stream.next<T>(s: Stream<T>, within: Int = -1): T? throws StreamError`, with `NoAnswer` and `GivenUp`.

```iii
export fn f(audio: Stream<Bytes>): Int {
  let n = 0
  while true { audio.next(within: 20) ?> { Ok(Some(b)) => { n += b.len() }, Ok(None) => { return n }, Err(NoAnswer) => {}, Err(GivenUp) => { return -1 } } }
}
```

In the meantime: `next_sound` in `src/live.iii` throws `provider/not_available`, before anything is connected.

## 2. WRONG: `String.json()` takes text that is no JSON

```iii
test "a" { expect "test-key".json() == None }   // fails: it gives Some
test "b" { expect "xxxxx".json() == None }      // fails too
```

`.get("a")` on such a value then stops the call with "this JSON can not be read". Any provider that looks at the body of an error
page can hit this. In the meantime: `json_of` of `provider-openai` looks at the text first.

## 3. Wanted: fields that a type leaves out could have a default (`a: String[] = []`), as parameters do.
