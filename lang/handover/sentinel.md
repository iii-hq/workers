# What the sentinel worker needs of the language

1. **WRONG ANSWERS: an enum in a text has quotes.** `"${status}"` is `"new"` with the quotes in it, and `check` says nothing. It broke a
   stored label, a fingerprint and an error text before a test found it:
   ```iii
   enum Status { New, Open }
   test "an enum in a text" { const s: Status = New
     expect "is ${s}" == "is new" }   // left: is "new"
   ```
   Needed: the name without quotes, or an error of `check`. Meanwhile `wire_name(e)` in `src/rows.iii`. Other workers may have it too.
2. **WRONG ANSWERS: a map that is not empty says that it has `""`**: see kanban.md, 3.
4. **Why a pattern is wrong.** `text.pattern()` is only None.
6. **Opening a file without following links** (`O_NOFOLLOW` for each part of the path), for `sentinel::source::read`. Meanwhile each part is
   looked at first, and a short moment stays open.
