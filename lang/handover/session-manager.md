# What session-manager needs of the language

1. **A second connection to an engine.** The adapter `bridge` connects to the engine at `adapter.config.url`, calls
   `session::store::*` there, registers a function of its own (`session::bridge::recv::<uuid>`) and observes
   `session::store::on-events` with it. Smallest example:
   ```iii
   resource Main = engine(setting "adapter.config.url")
   const meta = call("session::store::get-meta", { session_id }) with { engine: Main }
   ```
   Meanwhile `start()` in `src/main.iii` refuses `bridge` with a clear error.
2. **A function of one's own hides a method with the same name, and then calls itself.**
   ```iii
   fn make_folder(f: File) throws Bad = f.make_folder() ?> { Ok(_) => {}, Err(e) => throw Bad {} }
   ```
   `check` finds nothing, and the run ends with `recursion`. An error at `check` would do. Meanwhile it is called `new_folder`.
3. **Cutting a file: `file.cut(length)`.** An append that failed halfway has to be taken back. Meanwhile a log goes on in a new
   line, and a part of an upload is written anew.
5. **Unicode NFC:** `text.composed()`. `composed` in `src/names.iii` stands for it and gives the text back as it is.
6. **Hard links:** `file.link` makes a symbolic one. Meanwhile a fork copies the bytes.
7. **A folder that moves with its setting**, and `~/` in a setting. Meanwhile a change counts as rejected until the next start.
10. `--config <file>` for the first settings and `--manifest`.
