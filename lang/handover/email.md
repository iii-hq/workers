# email

Each point: what it is for, the smallest example, what stands in for it now.

1. **A stream of bytes that the caller reads as bytes**, as in `http.md` point 5: `response: Sink<Bytes>` with `to.send(b)` as a
   binary frame. Now: `write_raw` in `letters.iii` writes what is text and refuses the rest.
2. **Character sets.** `b.text("windows-1251")` with the names of the WHATWG list (Shift_JIS, GB18030, ISO 8859-2 and so on).
   Now: `in_charset` in `reading.iii` knows three.
3. **A field that is `null` in the answer.** `from: String?` with no value is left out of the answer. Wanted: a word at the field,
   such as `from: String? as null`.
4. **Defaults in a type**, as in `http.md` point 14: `type SmtpConfig = { starttls: Bool = true }`. Now: optional, with the
   default in the description.
5. **Something that runs when the settings changed**, as in `http.md` point 12. Now: a look each second in `keep_watching`.
6. **HTML entities**: `String.html_unescape()` beside `html_escape`. Now: a list of the usual ones in `reading.iii`.
7. **Base64 and quoted-printable in lines of 76**, and RFC 2047. Now: in `letter.iii` by hand. Not urgent.
