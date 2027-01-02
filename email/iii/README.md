# email, in iii

The `email` worker written in the iii language: the same functions, settings, error codes and event as the Rust worker in the
folder above, which stays the one that is released. SMTP, IMAP with `IDLE`, and the reading and writing of letters are written
here, without a library.

```bash
iiic build .
iiic test .
```

## What differs

- An answer leaves out a field that has no value. There it is `null`.
- `email::attachment::get` and `email::search` write texts into their channel, and not bytes. A part of a letter that holds
  other bytes than UTF-8 text fails with `E625`. Servers give attachments in base64, which is text.
- An attachment of `email::send` is `{ filename, content_type, source: { kind: "base64", data: "..." } }`. The Rust worker
  describes a `source` that it can not read, so there no attachment is sent.
- A server that says nothing for a minute while it answers a question about letters is given up. There the call, and all calls
  after it for the same folder, wait for ever.
- A query, a folder or a part with a line end in it is refused, so nobody can put a command of their own behind it.
- The texts after `imap ... failed:` and `smtp send failed:` are those of the server, with other words around them.
- New settings count within a second. Connections for reading are opened again when the account's own settings changed.
- `EMAIL_SMTP_HOSTS` and `EMAIL_IMAP_HOSTS` name the servers that the worker may reach. The default is every one.

## What is not there

- `--config <file>`, which seeds the settings, and `--manifest`.
- Character sets other than UTF-8, ISO 8859-1, ISO 8859-15 and Windows-1252. What can not be read is marked with U+FFFD.
- A letter inside a letter is listed as an attachment, with its size. It is not read.
- Rare entities of HTML, such as `&boxh;`, stay as they are in the text of a page.
- The tests of a login against a server on this machine.
