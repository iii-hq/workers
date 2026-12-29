# Copying sign-ins: the wire format, version 1

A person copies the sign-ins of sites they pick from a browser on their own
computer to iii, which may run somewhere else. Two programs take part:

- the **receiver** makes a code and later opens one package that was made for it.
  It is always the worker that uses the cookies: the worker of iii's browser, or
  the one that keeps an account's session. It is never a page. A page only shows
  the code, the four words and the counts;
- the **sender** (`copy-sign-ins`) takes the code, reads the picked cookies and
  makes that package.

Everything is encrypted from the sender to the receiver. Whoever only reads
along, in a trace, a log, an observer or a stored stream, sees the package's
length and nothing else. **A changed engine or a changed page isn't covered**: it
can show the person a code with a key of its own. The question below stops
somebody who can only change the code, and the four words show afterwards when
another package arrived in place of the person's.

[`test-data.json`](test-data.json) has known keys, a known code and package,
their four words, and a case for every refusal below. An implementation is
right when it agrees with that file. [`make-test-data.mjs`](make-test-data.mjs)
makes it with nothing but Node.js, and is a second implementation to read.
[`rfc9180.json`](rfc9180.json) is the RFC's own test vector for the encryption
used here; the script and the crate are held to it.

"Bytes of a text" are its UTF-8 bytes. `|` puts bytes one after the other, and
`0x00` is one zero byte. "base64url" is RFC 4648 section 5 without padding.

JSON is read strictly, in the code and in the package: bytes that aren't valid
UTF-8 are refused, and so is an object with the same field twice, at any depth.
Many readers let the last one count and replace a wrong byte, JavaScript's
`JSON.parse` and `TextDecoder` among them, so a receiver has to look for both
itself: two readers must never see two different things in the same bytes.

## The code

```
iii-sign-ins-1.<base64url of a JSON object>
```

At most 1000 characters, all ASCII: one line of a terminal. Space around it is
cut off. The object:

| Field | | |
|---|---|---|
| `receiver` | text | what kind of receiver this is: `browser`, iii's browser, or `account`, an account of a service |
| `address` | text | the address the person has this iii open at |
| `into` | text | where the sign-ins go, in the receiver's words, such as the name of a browser profile. 1 to 80 characters, no control character |
| `sites` | `"any"`, or an object | which sites it takes |
| `sites.service` | text | the one service it takes them for; as `into` |
| `sites.hosts` | 1 to 16 texts | that service's hosts, in lower case, without a dot in front |
| `until` | number | when the code ends, in whole seconds since 1970 |
| `key` | text | base64url of the receiver's X25519 public key, 32 bytes |
| `secret` | text | base64url of 16 random bytes |

All of them have to be there, and no other: one that is missing or unknown could
be a limit the sender doesn't know of. `null` is not the same as absent, here and
below, and is refused. An `account` names its service; `"any"` is refused for it.

`address` is a scheme, a host and a port that isn't the scheme's own, as
JavaScript's `new URL(address).origin` writes it: `https://iii.example.com`,
without a slash at the end. `http` is only for `localhost`, names below it and
loopback addresses.

The key pair and the secret are made anew for every code. The code is a secret:
who has it can send, and read nothing.

Every field is what the maker of the code says about itself. They are shown to
the person and prove nothing. What they do is this: the whole code is part of the
encryption, so a package made for a code with another address, another host or
another end doesn't open.

### What the sender does with it

- It asks the person for the address **before** it takes a code, and compares the
  two. Another one is refused before a cookie is read. It never takes the address
  from the code, and doesn't show the one in there either: a stranger's code
  would only tell the person what to type.
- After `until`, by its own clock, it refuses the code. The receiver's clock is
  the one that counts.
- It asks the receiver at the typed address whether it knows the code, as "The
  question" says, and stops if it doesn't. No cookie is read before.
- With `"any"` it offers every site and picks none beforehand. For a `browser` it
  says that agents that may use this profile are signed in there too.
- With a service it says for which one and names its hosts, offers only the sites
  these are in, and counts and sends only the cookies of those hosts. When one of
  them is a site itself, such as `example.com`, it says that such a sign-in is also
  valid at every other address of it.
- It sends only to exactly the typed address: it follows no redirect, takes no
  invalid certificate, and never falls back to `http`.

A cookie is **of a host** when its `domain` is exactly that host. For
`app.example.com` that leaves out what is set for all of `example.com`, although a
browser would send it there: it opens more than that host. A service whose
sign-in lives there has to name `example.com` as well.

A **site** is the registrable domain of a host by the Public Suffix List:
`github.com` for `gist.github.com`. An address, `localhost` and a public suffix
are sites of their own.

## The question

Before it reads anything, the sender sends the `id` of the code to the address
the person typed, those 16 bytes and nothing else. `id` is the first 16 bytes of
SHA-256 of `"iii-sign-ins-1 id" | 0x00 | code`. It says nothing about the code to
somebody who doesn't have it.

The receiver answers yes when it knows a code with this `id` that can still be
used, else `other_code` or `code_over`. Asking doesn't use the code up and doesn't
count as a wrong package. Without a yes the sender stops: the code the person
pasted isn't the one that was made there.

The four words can only be compared once the package is out. This is the one check
that comes before.

## Where it goes

Several receivers can sit behind one address. Each value of `receiver` has one
name there, always the same, with two functions below it:

| `receiver` | Name |
|---|---|
| `browser` | `browser::sign-ins` |
| `account` | `web-sessions::sign-ins` |

| Function | Input | |
|---|---|---|
| `<name>::knows` | `{ "id": "<base64url of the 16 bytes>" }` | the question |
| `<name>::receive` | `{ "package": <a stream> }` | the package |

Both answer `{ "answer": "yes" }`, or one of the words under "Refusals" in place
of `yes`, and nothing else. For the package, `yes` says that it was opened.

The sender calls them over the console at the typed address, the way its page
does: through the worker socket at `/ws`, `wss` for `https`, and `ws` only for
this computer itself. A stream goes through the socket beside it, as every iii
SDK does it. The sender chooses the name by `receiver`, and never takes it from
anywhere else.

It connects under a name with a random end, new for each start, such as
`copy-sign-ins:0a1b2c3d`. An engine has one live connection per name in each
namespace, so a fixed name would keep out a second copy, and the person while
anybody sits on it. In another namespace somebody else can have the same one. The
pattern is a fixed part of the format: a receiver lets in exactly
`^copy-sign-ins:[0-9a-f]{8}$`, and not whatever begins like it. The name is no
proof of who it is, since any connection can take one: nothing more than taking
in a question and a package may hang on it.

The console puts the connection into its own namespace, and a call that names
none goes to the engine's namespace `default`. So the sender finds out which one
it is in, once for each connection, and names it in both calls:

1. It calls `engine::workers::info` with `{ "name": "<its own name>" }`. The
   answer has `worker.name` and `worker.namespace`. The error `NOT_FOUND` says
   that the engine doesn't know the name yet, since it gives a connection its name
   a moment after it is there, or that several have it and none of them in
   `default`. When somebody in `default` has it, the answer is about that one.
2. So the answer is only a hint. The sender has a function of its own,
   `copy-sign-ins::` with the eight digits of its name, registered as `private`:
   the engine lets nobody call such a function but the connection that has it. It
   calls that one in the namespace from the answer. Only when it runs, the
   namespace is the sender's own. The function also hears from the engine which
   connection it is (`caller.worker_id`).

After an error, no answer in two seconds, a namespace that isn't 1 to 128 of
`a-z`, `0-9`, `-` and `_`, or a function that didn't run, it begins again with the
first step. After ten seconds it stops and sends nothing. It never calls a
receiver without naming a namespace, and asks it nothing before: a receiver
refuses a call without a name. (The list of all connections,
`engine::workers::list`, leaves out who gave no process id.)

Before the package it calls its own function once more. When the connection isn't
the same any more, it looks its namespace up again and asks `knows` again, and
without a second yes nothing is sent.

The namespace only says where the calls go. It is no proof of who answers there,
and the sender shows it to nobody.

- **A caller that isn't let in** gets an error in place of an answer, and none of
  the words under "Refusals". Before the package was sent, the sender says that
  nothing was copied. After it, any error counts as no answer.
- **A receiver that isn't there** is one that doesn't know the code. The sender
  takes a missing function for `other_code`, and stops before it reads anything.
- **For `account`, one worker answers for all.** When the `id` belongs to a code
  another worker made, it passes the question on, and later the package, still
  encrypted: only the worker that made the code has the key.
- **An `id` that reaches the wrong worker does no harm.** It is no secret and
  opens nothing. Whoever knows an `id` can use up the code with five wrong
  packages; then the person makes a new one.

## The package

```
version | id | enc | sealed
   1      16    32    16 or more bytes
```

| Part | |
|---|---|
| `version` | `0x01` |
| `id` | as in "The question" |
| `enc` | HPKE's encapsulated key |
| `sealed` | HPKE's ciphertext with its tag |

`code` is the text of the code exactly as it was made, from `iii` to its last
character. The whole package has 65 to 4 194 304 bytes (4 MiB).

HPKE is RFC 9180, base mode, one message:

| | |
|---|---|
| KEM | DHKEM(X25519, HKDF-SHA256), `0x0020` |
| KDF | HKDF-SHA256, `0x0001` |
| AEAD | AES-256-GCM, `0x0002` |
| `info` | `"iii-sign-ins-1 package" \| 0x00 \| code` |
| `aad` | `version \| id` |

Nothing else is allowed, and nothing is negotiated. Both sides use a finished
HPKE implementation. WebCrypto, which Node.js has too, knows all three parts, so
one in TypeScript needs no cryptography of its own.

The secret is part of `info`: a package made without the exact code doesn't
open. It is not HPKE's pre-shared key, which has to have 32 bytes.

The package is the whole content of a stream. The call that brings it carries
the reference to that stream and nothing else. The receiver stops reading as soon
as there is more than a package may have.

The stream has one minute to arrive whole. One that takes longer or breaks off
gets an error in place of an answer; it isn't a wrong package, and the code can
still be used. The sender waits 75 seconds for the answer.

A receiver reads one package at a time. While it reads one, another for the same
code gets `code_over`, although `knows` still says yes: so a slow package blocks
its code, for a minute at most. It never blocks the next code. When a code is
over, or a new one takes its place, the receiver stops reading for the old one at
once, and answers `code_over`.

## What is inside

The bytes of a JSON object. A field that isn't listed is refused.

```json
{
  "sites": [
    {
      "site": "example.com",
      "cookies": [
        {
          "name": "sid",
          "value": "made-up",
          "domain": "example.com",
          "host_only": false,
          "path": "/",
          "expires": 4102444800,
          "secure": true,
          "http_only": true,
          "same_site": "Lax"
        }
      ],
      "left_out": { "partitioned": 2 }
    }
  ]
}
```

- `sites`: the sites the person picked, each once, also one without cookies.
- `site`: as under "The code". `domain`: a host in lower case, without a dot in
  front, that belongs to the site: it is the site or below it. An IPv6 address is
  in brackets.
- A site without a registrable domain (an address, `localhost`, the `wiki` of an
  office, a public suffix) has only cookies of its own: `domain` is the site, and
  `host_only` is `true`.
- `host_only`: `true` when the cookie is that host's alone, `false` when the hosts
  below get it too. A host-only cookie has to be set by its address, without a
  domain; naming one would widen it.
- `path`: begins with `/`.
- `expires`: whole seconds since 1970. Absent when the cookie ends with the
  browser.
- `same_site`: `Strict`, `Lax` or `None`. Absent when the cookie doesn't say it.
  It has to stay that way: `None` would send it along with more requests.
- `name`, `value` and `path` have no control character but a tab.
- `left_out`: how many cookies of the site stayed behind, by reason, each at
  least 1. `partitioned`: valid only inside another site. `container`: of a
  Firefox container or a private window. `locked`: encrypted with a key the
  sender couldn't get. `expired`. `unreadable`.
- `left_out.other_host`: the cookies of none of the hosts the code names. It says
  for which hosts they were, so that a person sees what a service's description
  lacks: `{ "cookies": 3, "hosts": ["example.com", "login.example.com"] }`.
  `hosts` has 1 to 16 of them, each once, in the order of their bytes, and not
  more than there are `cookies`. Each belongs to the site as a `domain` does, and
  is none that the code names. When there are more, these are the first 16. With
  `"any"` there is no `other_host`.

## The four words

Both sides show four words once the package has arrived, and the person compares
them before anything is loaded:

1. SHA-256 of `"iii-sign-ins-1 words" | 0x00 | code | enc`.
2. Its first 44 bits, as four numbers of 11 bits, the highest bit first.
3. For each number, the line of [`words.txt`](words.txt) with that number,
   counted from 0.

The code holds the receiver's key and `enc` is the sender's, so the words differ
as soon as somebody in between swaps one of them. To hit the same four, they
would have to try 2^44 keys while the code is valid. The words say that both
sides talk to each other. They don't say who the other side is: a stranger's
receiver shows matching words too. For that the sender shows the address first.

When they differ, the package is already out, and somebody may have opened it.
The sender asks whether they are the same, and after a no, or when the page shows
none, it tells the person to cancel, and to sign out of these sites on all
devices. It says the same when the receiver refuses the package or gives no
answer: from the moment it was sent, it may have been read. A `yes` of the
receiver is only what somebody there says. The sender calls nothing done before
the person has said that the words are the same.

## What a receiver has to do

1. Be the worker that uses the cookies. The private key never leaves it, and no
   page, no other worker and no file gets it.
2. Make a new key pair and secret for each code. Keep with the key what the code
   is for: the service and its hosts come from that service's registered
   description, never from whoever asks for the code. `address` can only come from
   the page, which knows where it is open. It is there to be compared, and a wrong
   one only gets the code refused.
3. Take a package for 300 seconds after making the code, once. After the first
   that opens, after five that carry the code's `id` and don't open or have a
   wrong content, or when the time is up, the code is over and the private key is
   wiped.
4. Read a package no further than it may be long, and keep no more of it than its
   first piece before the bytes name a code that waits.
5. After opening, **decide by itself what to keep**. With `"any"`, everything.
   With a service, only the cookies of its hosts, as "What the sender does with
   it" defines them. The others are wiped at once and added to their site's
   `other_host`, with their hosts. A sender that sent them is no reason to refuse
   the rest.
6. Show beside the code: "Only use this code if you opened this page yourself."
7. Show the four words, the sites and the counts, and load only when the person
   says so.
8. Keep what arrived in memory only, for ten minutes at most. Wipe it after
   loading, after "Cancel" and after that time.
9. Hold a cookie to its site, as "What is inside" says it. A receiver without
   the Public Suffix List takes every name without a dot for one that has no
   registrable domain, and leaves the rest to the browser, which takes no cookie
   for all of a public suffix.
10. Answer, log and report counts and the words below, nothing else: no name, no
    value, no code and no key in an answer, an error, a log, a trace, an event or
    a file.
11. The functions that make a code and load a package are refused to agents and
    to every worker that calls for others.

## Refusals

For a code, by the sender, checked in this order:

| | |
|---|---|
| `other_version` | it begins with `iii-sign-ins-`, another number and a dot |
| `not_a_code` | anything else that breaks a rule of "The code" |
| `other_address` | its `address` isn't the one the person typed |
| `code_over` | `until` is in the past |

For the question, by the receiver: `other_code` and `code_over`, as below. Another
length than 16 bytes is `other_code`.

For a package, by the receiver, checked in this order, which is the one in which
the bytes arrive. After a refusal it reads no further:

| | |
|---|---|
| `other_version` | another first byte |
| `other_code` | an `id` that belongs to no code the receiver knows |
| `code_over` | the code was used, is too old, was cancelled, or had five wrong packages; or a package for it is arriving already. A receiver that forgot the code says `other_code` |
| `too_large` | more than 4 194 304 bytes |
| `malformed` | fewer than 65 bytes |
| `not_opened` | HPKE doesn't open it: another code, or a changed byte |
| `bad_content` | anything that breaks a rule of "What is inside" |

A receiver that has the whole package at once may look at its length first. That
only matters for a package with two things wrong, and the sender does the same
after every refusal of a package.

A key that X25519 can't use (its shared result is all zeros) only shows when the
sender encrypts. It is `not_a_code` then.

## Changes

Any change that an older implementation wouldn't understand gets a new number:
in the code's beginning, in `version` and in the three texts with
`iii-sign-ins-1`. The two sides never settle on a version together.
