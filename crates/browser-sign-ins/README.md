# iii-browser-sign-ins

Copies sign-ins from a browser on a person's own computer to another computer:
to iii's browser, or to anything else that keeps to
[the wire format](wire/FORMAT.md). The person starts it, says where they go,
picks the sites one by one, and says yes each time.

```bash
copy-sign-ins
```

The code comes from the browser page of that iii: "Copy sign-ins from another
browser…" in its ⋮ menu. The entry is hidden until there is a release of this
program.

## What it does

1. Asks for the address of the person's iii, and shows it in large, with whose
   computer it is and a note when it is a new one. Only `https`, or this computer
   itself. The address never comes from a code, a link or a file.
2. Lists the browsers here and their profiles. One that can't be read is listed
   with the reason.
3. Asks for the code that the page there shows. It is good for five minutes and
   one use, and only when it was made at the address the person typed. It says
   whether it takes any site or one service: then only the cookies of that
   service's hosts are offered, counted and sent.
4. Asks that address whether it knows the code, and stops if it doesn't. No
   cookie is read before.
5. Shows the profile's sites with how many cookies each has. None is picked.
6. Says which sites go to which address, what is kept there, and that agents
   that may use that profile are signed in there too. The yes is whose computer
   it is, with or without the ending, or its whole name. A part isn't enough.
7. Says why the keychain or the keyring is about to ask, if it is needed.
8. Reads the cookies of the picked sites, encrypts them to the key in the code
   and hands the package over. Whoever only reads along can't open it. Whoever can
   change that iii's page or its engine can, so it all depends on the address.
9. Shows what was sent per site, what was left out and why, and four words, and
   asks whether the page there shows the same. After a no it says what to do: the
   package is out by then. Only a yes puts the address among the known ones. When
   that side refuses the package, or the connection breaks off, the program shows
   the words too, and says to sign out of those sites: it may have been read.

`--version` and `--notices` only print something, and look at nothing. Otherwise it
runs only with a terminal on both ends, so a script or an agent can't start
it through a pipe. A program that brings a terminal of its own can still pose as
a person: this keeps accidents out, not an attacker who already runs programs
as that person.

## How it reaches iii

Over the console at the typed address, through the worker socket its own page
uses (`/ws`), as `copy-sign-ins:` and eight random digits, new for each start. It
follows no redirect and takes no certificate this computer doesn't trust. That
side learns the program's name and version, the `id` of the code and the encrypted
package: not what this computer is called, no traces, and no `III_TOKEN` from the
environment.

- **It has no way to sign in.** Where the address asks for a sign-in of its own
  before it lets anybody to iii, the program gets no connection, and says so. A
  network that knows the computer itself, such as a tailnet, is fine.
- While it is connected there is a note of it in `~/.iii/run`, with the address,
  as for every iii worker on this computer.

## Which browsers

| Browser | macOS | Linux | Windows |
|---|---|---|---|
| Chrome, Chromium, Edge, Brave, Vivaldi, Opera, Helium | yes | yes | shown, can't be read |
| Arc | yes | - | - |
| Firefox, Zen | yes | yes | yes |
| Safari | with Full Disk Access | - | - |

On Windows, Chromium binds the key of its cookies to the browser itself. The
browser has to be closed while its cookies are read; Safari may stay open.

## What stays behind

Only cookies are copied: no passwords, no local storage. A cookie that iii's
browser can't take over as it is stays behind and is counted, never changed so
that it fits: one valid only inside another site (partitioned), one of a Firefox
container or a private window, one locked with a key that can't be had, an
expired one, and one that isn't readable text.

## What is kept from view

- No message, error or `Debug` names a cookie, a value, a code or a key. They are
  `Secret`, which prints `[hidden]` and is wiped when dropped. **Not wiped**: the copy
  of the database in SQLite's memory, with the cookies of every site, and what the
  system's keyring hands over. They are gone when the program ends. In a receiver,
  the key of a code is wiped with the code, but for the one copy on the stack in
  which the library gives it back when it is made.
- A database is copied into memory, never to the disk. When the browser left it in
  a state that only the browser can tidy up, the program says so: start it once,
  quit it, and try again.
- Beside a database with an open log SQLite may put the `-shm` file the browser
  itself has there. It is an index of the log, with page numbers and no cookie.
- Crash dumps are switched off on macOS and Linux before anything is read. On
  Windows that isn't done yet.
- The names and values of sites that weren't picked are not asked for. The copy
  in memory holds them for a moment, as the browser's own file does.

## The parts

| Part | What it is |
|---|---|
| `sources(host)` | the browsers and their profiles |
| `sites(host, browser, profile)` | the sites of a profile, counts only |
| `read(host, keys, browser, profile, picked)` | the cookies of the picked sites |
| `Address` | the computer they go to |
| `Code`, `seal` | the sender's half of the wire format |
| `Offer` | the receiver's half: makes a code and opens one package |
| `Destination` | asks the address about the code, and carries the encrypted package there |
| `Console` | the one there is: through the worker socket of iii's console |
| `front::run` | the conversation with the person |

A receiver takes the crate with `default-features = false`: the format alone,
without anything that looks for a browser.

`Host` names the folders to look in and `KeyStore` answers for the keychain.
Tests pass a temporary folder and a made-up key; none may look at a real
profile, keychain or keyring.

[`wire/`](wire) has the format as a document, test data for a second
implementation, and the script that makes it. After a change to the script:
`node wire/make-test-data.mjs > wire/test-data.json`.

The finding and reading of browsers is ported from T3 Code (MIT), see
[`NOTICE`](NOTICE). `copy-sign-ins --notices` prints it.
