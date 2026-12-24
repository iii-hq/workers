# iii-sealed-package

A file that one iii engine seals for one other. Whoever carries it (iii cloud,
a disk, a chat) can't read it or change it, and the engine that opens it knows
which engine sealed it. The crate knows nothing of what is inside, of what the
engines are called, or of the network.

```rust
let mine = SecretKey::generate();
// The sender says the size first: it is part of what is sealed.
seal(Kind::Canvas, (&mine, &theirs), size, content, &mut package)?;

// The receiver, with the key it already has of the sender.
let incoming = unseal(package, &mine, &theirs)?; // who and what: true from here
if incoming.kind() == Kind::Canvas {
    let content = incoming.open(MOST, &folder)?; // all of it, or an error
}
```

`Header::read` tells who a package *says* it is from, to find their key; that
is only what somebody wrote until `unseal` returned.

## What it promises

- **Only the engine it is for reads it.** Its content, and even its kind, are
  sealed with a key that this package alone has.
- **It is from who it says.** Nobody makes a package of A's for B without A's
  key or B's (see below), and none is opened without saying whose it should be.
- **It arrives as it was sent, or not at all.** A byte changed, a block cut,
  moved, repeated or brought from another package, a size that lies: refused.
- **Nothing is handed over before all of it was checked.** `Opened` is the only
  thing with the content in it, and only a whole package becomes one. Until
  then the content waits in memory or, past 1 MiB, in a file without a name in
  the folder you give: a crash leaves nothing behind. On Windows a file has a
  name while it is open: nobody else can open this one, Windows deletes it when
  the process ends, however it does, and only a machine that loses its power
  leaves a `.tmp…` there.
- **It takes the same memory whatever its size**: under 2 MB for 200 MB. What it
  takes of the disk is the size in its header, which is compared with your
  limit before the first block is read. Nothing in it is compressed.

## What it doesn't

- **Whoever steals B's key opens everything that was ever sent to B** and that
  somebody kept. There is no forward secrecy: the sender's part is new in each
  package, and B's is always the same key.
- **Whoever steals B's key can also write to B as anybody**, not only read. That
  is how HPKE's auth mode works: the proof is made of a secret that both sides
  have. Whoever steals A's key writes as A, and can't read what A sent.
- For the same reason **B can't prove to somebody else that A wrote it**: B could
  have.
- **Whoever carries it sees** both public keys, the size of the content to the
  byte, the package's id and, of course, when it passed. Not the kind; but a
  size hints at it (a receipt is small, a canvas isn't), and nothing is added to
  hide that.
- **The same package can be delivered twice**, by whoever carried it or kept it,
  the next day or in ten years. It opens each time. The caller has to remember
  the ids it took in (`Header::id`) **for good, also of what was deleted since**:
  one that forgets them brings back what a person threw away.
- **It doesn't know whose a key is.** Two people who compared their keys know;
  the crate only asks which key it should be.
- It isn't made to resist a quantum computer that reads, one day, what somebody
  keeps today.
- **It protects a key only from its own use of it.** An engine's key is for HPKE
  and for nothing else, and each use has an `info` of its own (a package's is
  below). The same 32 bytes in another protocol, as they are, could make one of
  the two open the other: a signature or a session needs a key of its own.
- What is inside is what A wanted to send. It is A's, and it isn't safe because
  of that: its names, sizes and pages are still to be checked by who opens it.

## The format, version 1

Numbers are big-endian.

| Bytes | What |
| --- | --- |
| 8 | `iii-seal` |
| 2 | the version, 1 |
| 16 | the package's id, random |
| 32 | the sender's public key, X25519 |
| 32 | the recipient's public key, X25519 |
| 8 | the size of the content |
| 32 | HPKE's `enc`, the one-time public key |
| 64 | sealed: the key of the blocks (32), the kind (16), and the tag (16) |
| … | the blocks |

**The seal** is HPKE ([RFC 9180](https://www.rfc-editor.org/rfc/rfc9180)) in auth
mode, one message: DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, AES-256-GCM. Its
`info` is `iii-sealed-package-v1`, and its `aad` is the 98 bytes before `enc`,
as they travel: the seal of one package opens under no other header.

**The key of the blocks** is 32 random bytes, made for this package and this
recipient. Something sent to two engines is two packages.

**The kind** is its name in ASCII and zeros: `canvas`, `round`, `notes`,
`receipt`, `take-back`. Another one is refused by its name before any block is
read.

**A block** is 64 KiB of the content, AES-256-GCM without `aad`, its tag (16)
after it. The last one has what is left, 1 byte to 64 KiB; an empty content has
one empty block. The nonce is the block's number from 0 in 11 bytes, then `1`
for the last block and `0` for the others. After the last block there is
nothing.

A package has 194 bytes and 16 more for each block over its content: 200 MB have
49,026.

`tests/vectors` has four packages with every key and nonce that made them, and
`check.py`, which opens them without this crate and without its HPKE. They stay
as they are: another way of writing any of this is version 2.

## Development

```bash
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo test --release --test large -- --nocapture   # 200 MB: time and memory
python3 -I tests/vectors/check.py                  # needs `cryptography`
```
