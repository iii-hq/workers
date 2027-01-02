# What the kanban worker needs of the language

1. **The compiler falls over on a record that holds itself in a map, or through a second record.** `check` finds nothing, `test` and
   `build` panic (`src/low/read.rs:253`, "a type is missing in ..."):
   ```iii
   type Tree = { here: Int, inside: Map<String, Tree> }
   ```
   `inside: Tree[]` works, so `src/keeping.iii` has the name of each part in the part.
2. **`text.json()` takes a text that was cut off** for what it has up to there: `"{\"a\":{\"b\":1,".json()` is an object, and `nonsense`
   is the text `nonsense`. A board file read that way would be written back with half of its tickets. `is_json` in `src/keeping.iii`
   looks at the text first. A `json()` that gives None for it would do.
3. **WRONG ANSWERS: a map or a set that is not empty says that it has `""`.** `get("")` gives a made-up, zeroed value, and `has("")` is
   true. Seen with `Map<String, _>` and `Set<String>`, not with Int keys or `memory`. It matters wherever a lookup by a caller's text
   decides something:
   ```iii
   test "empty key" {
     let m: Map<String, Int> = map()
     m.set("a", 4)
     expect m.get("") == None   // left: 0
   }
   ```
   Nothing is built around it here. The test `a lookup gives each ticket once and each missing key once` of kanban fails until it is mended.
4. (Solved: the baggage of a caller.)
5. **One event with another payload per observer.** `kanban::on-change` sends the whole ticket or its summary, as the observer asked.
   Here each change is told twice and a condition picks one. Needed: a payload made in `for`, from what the observer asked.
6. (Solved: a text or an object.)
7. **`<worker>::on-config-change` is taken by the language**, and its reader of settings may run after an observer of
   `configuration::on-updated`. Needed: `config ~> { .. }`, run after the settings changed, with the ones before.
