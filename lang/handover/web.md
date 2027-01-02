# Gaps met by `web`

1. **`has("")` is true of every set and map, and `get("")` of a map gives a value that nobody put there.** Wrong answers, without an error:
   ```iii
   test "an empty key" {
     expect !set(["a"]).has("")      // fails: true
     let m: Map<String, Int> = map()
     m.set("a", 1)
     expect m.get("") == None        // fails: Some(0)
   }
   ```
   Every worker that looks up a text from outside is open to this. Here: a check for the empty text in front (`on_own_lines`).
2. **Looking up a name**, without dialing it: `addresses_of("example.com"): Ip[]`, as `getaddrinfo` does. Every address has to be
   checked before the first packet goes out. Meanwhile `src/names.iii` asks the name server of `/etc/resolv.conf` over TCP (90 lines).
   It is one function, `addresses_of`. On macOS and on a server that answers only over UDP it finds nothing, and then nothing is fetched.
3. (Solved: baggage.)
4. A `misread` that answers, and does not throw: `misread (why) => { ok: false, error: "invalid_payload", message: why }`. The
   original promises an envelope for every failure. Meanwhile: an error with that code.
5. (Solved: an observer by a setting.)
6. Tests: a listener without a `port(..)` in the interface of the worker. The fetch itself was tested in a copy of the folder.
7. Gzip, if the original ever asks for it. It does not now.
