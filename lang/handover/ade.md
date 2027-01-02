# ade

Each point: what it is for, the smallest example, what stands in for it now.

1. **A call through one's own observer gets no answer in `iiic test`**, and its `timeout` does not end it. The test hangs without
   a word when it waits for a turn that the caller holds.
   ```iii
   export event asset as "asset"(path: String) for (path: String) if false
   joins (id, asked) => { take(id, asked.path) with { wait: false } }
   export fn content(path: String): { content: String } = { content: path }
   adeu::asset { path: "x" } ~> content
   fn take(id: String, path: String) {
     const r = call("adeu::asset", { path }) with { through: id, timeout: 3000 } ?> { Ok(_) => "ok", Err(e) => e.code }
     M.set(r, true)
   }
   test "one" { sleep(5000)  expect M.len() == 1 }   // 0
   ```
   Seen in a test only. Whether it is so in a running worker is not known. Now: the test of `assets.iii` calls `switch_off`, which
   takes no turn. How assets are fetched has no test.
2. **The value of an enum in an observer at the top of a file.** `ade::ui::asset { kind: "style", .. } ~> f` is refused for
   `kind: AssetKind`, and so is `Style`. Now: `type KindName = String where ..` and `kind_named`. The schema shows a pattern
   in place of the three names.
3. **Ending an observer that was taken**, with a code. An asset is fetched after `joins`, and may be too large.
   `reject(id, "UI_ASSET_TOO_LARGE", "..")`. Now: `turn_away` writes to the log.
4. **Metadata in a call through one observer.** The original gives `for_observer`. Now: it is lost.
5. **A place from two settings, a range of ports, a place that moves**: points 2 and 3 of `http.md`. Here also `data_dir`, a folder
   from a setting that may change while the worker runs.
6. **A folder in the program**: `embed("dist/web")` as a folder to read, with files that are no text. Now: a folder beside it.
7. **A `config` block whose entry has another name** than the worker (`console`), and that other code adds keys to. Now:
   `settings.iii` and `schema.iii` keep the entry by hand.
8. **The name of this machine**, for the list of devices in iii Cloud. Now: `iii ADE`.
9. **`Bytes ^ Bytes`**: point 10 of `http.md`. Each message of a page goes through it here. Also, a relay sends what a page
   chose, so its frames to an engine should have a random mask and not one of zeros.
10. **YAML in the library**, read and written. Now: a copy of `yaml.iii` of iii-directory, and `yaml_text` in `compose.iii`.
    Anchors and tags are refused.
11. **An object of JSON that keeps the order it was written in.** `yaml_in("b: 1\na: 2")` has the keys `a`, `b`. Now:
    `names_below` in `compose.iii` reads the order from the text again.
12. **Waiting for a change of a file**: `for c in Folder.changes() { .. }`. Now: `watch.iii` looks every half second while
    somebody observes.
13. **Whether an observer was taken**: `ready()` of a handle, to observe again in another way after `INVALID_ARGS`. For a
    harness from before the `input` of `on-pre-generate`. Now: nothing stands for it.
14. **A default in a type of one's own**, `type Generation = { tools: Named[] = [], .. }`. Now: `Named[]?` and `.or([])`.
15. **A target with more than one parameter by its name**: `hook::x ~> stamp_session` is refused, and
    `~> ade::working-directory::stamp-session` works. The fix in the message does not say so.
