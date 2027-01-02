# What memory needs of the language

Nothing blocks it any more. These cost something:

1. **Whose observer a call came through.** `observer()` gives an id, and who placed it can be anybody. `delivered` in
   `src/seams.iii` asks the engine for it with three calls, at each step of a turn too. Wanted: `own_observer(): Bool`.
2. **A folder that moves with its setting** (point 4 of `secrets.md`). Meanwhile a change is rejected until the next start.
3. **The time zone of the host:** `Zone.local()`. Meanwhile `own_zone` in `src/types.iii` reads `TZ` and `/etc/localtime`.
4. (Solved: `observe` with an id, and `news`.)
5. (Solved.)
6. **First settings that differ from the default of a missing field.** `local_only` starts as true in the one, not in the other.
   So it can not use `config strict` and reads the settings itself.
7. **Arithmetic that wraps:** `a.wrapping_mul(b)`, for FNV-1a. Meanwhile it is done in parts.
8. **Numbers of 32 bits (`f32`).** Vectors are rounded to 9 places, and scores are counted in 64 bits, so a last digit may differ.
9. **Patterns:** the positions and names of groups.
10. `--config`, `--manifest`, and a watch on the files of the screens.
11. **The worker's name in `as` doubles without a warning.**
    ```iii
    export fn create as "memory::bank::create"() = ..   // becomes memory::memory::bank::create
    ```
    `check` should say so.
12. **A function can not be kept in a `const`**, nor in a list of functions.
13. **Tests:** `engine::*` can not be replaced by `with` (point 9 of `approval-gate.md`), and `with` needs a mesh file (point 8 there).
14. **`read<T[]>()` does not check the rules of `T`** (point 1 of `memory-consolidate.md`).
