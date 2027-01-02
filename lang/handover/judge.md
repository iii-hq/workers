# What the judges need of the language

1. **`misread` can only throw.** The judges answer a request that is none with a normal result. Wanted:
   ```iii
   export fn f(n: Int): Reply misread (_) => NotJudged { code: InvalidRequest }
   ```
   Meanwhile: it throws the code `invalid_request`.
2. (Solved: the baggage of a call.)
3. **`String.json()` takes text that is no JSON**, as in `provider-openai.md`. Meanwhile: `src/json.iii` looks at the text first.
   It also finds a name that an object has twice, which nothing in the library says.
4. An object read from JSON has its names sorted, and `j.text()` has them as they came. The order is part of a prompt, so
   `src/python.iii` of the local judges walks the text. Wanted: `Json.fields(): { name: String, value: Json }[]` in their order.
5. `-0.0` and `1.0` in a Float become `0` and `1` in JSON.
6. Schemas can not say `additionalProperties: false`, `maxItems`, `maxProperties`, or that a setting is a password.
7. Nothing says how many cores the machine has.
8. It is not written anywhere whether the runtime puts payloads into traces, and how to turn that off.
