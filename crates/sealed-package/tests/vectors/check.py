"""Opens the packages of this folder without the crate, and without its HPKE:
RFC 9180 (auth mode) by hand, over X25519, HMAC-SHA256 and AES-256-GCM.

    python3 -I check.py      (it needs the package `cryptography`)
"""

import hashlib
import hmac
import json
import pathlib

from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

HERE = pathlib.Path(__file__).resolve().parent
KEM = b"KEM" + bytes([0, 0x20])
HPKE = b"HPKE" + bytes([0, 0x20, 0, 1, 0, 2])
BLOCK = 64 * 1024 + 16


def extract(suite, salt, label, ikm):
    key = salt or bytes(32)
    return hmac.new(key, b"HPKE-v1" + suite + label + ikm, hashlib.sha256).digest()


def expand(suite, prk, label, info, size):
    info = size.to_bytes(2, "big") + b"HPKE-v1" + suite + label + info
    out, last, n = b"", b"", 1
    while len(out) < size:
        last = hmac.new(prk, last + info + bytes([n]), hashlib.sha256).digest()
        out, n = out + last, n + 1
    return out[:size]


def open_seal(me, sender, enc, sealed, aad, info):
    shared = me.exchange(X25519PublicKey.from_public_bytes(enc))
    shared += me.exchange(X25519PublicKey.from_public_bytes(sender))
    about = enc + me.public_key().public_bytes_raw() + sender
    prk = extract(KEM, b"", b"eae_prk", shared)
    secret = expand(KEM, prk, b"shared_secret", about, 32)
    context = b"\x02" + extract(HPKE, b"", b"psk_id_hash", b"")
    context += extract(HPKE, b"", b"info_hash", info)
    secret = extract(HPKE, secret, b"secret", b"")
    key = expand(HPKE, secret, b"key", context, 32)
    nonce = expand(HPKE, secret, b"base_nonce", context, 12)
    return AESGCM(key).decrypt(nonce, sealed, aad)


def open_package(package, me, sender, info):
    head, enc, sealed, rest = package[:98], package[98:130], package[130:194], package[194:]
    assert head[:10] == b"iii-seal\x00\x01"
    assert head[26:58] == sender and head[58:90] == me.public_key().public_bytes_raw()
    held = open_seal(me, sender, enc, sealed, head, info)
    key, kind = held[:32], held[32:].rstrip(b"\0").decode()
    blocks = [rest[at : at + BLOCK] for at in range(0, len(rest), BLOCK)]
    content = b"".join(
        AESGCM(key).decrypt(n.to_bytes(11, "big") + bytes([n + 1 == len(blocks)]), block, None)
        for n, block in enumerate(blocks)
    )
    assert len(content) == int.from_bytes(head[90:98], "big")
    return head[10:26].hex(), key.hex(), kind, content


told = json.loads((HERE / "vectors.json").read_text())
me = X25519PrivateKey.from_private_bytes(bytes.fromhex(told["to"]["secret"]))
sender = bytes.fromhex(told["from"]["public"])
for one in told["packages"]:
    package = (HERE / f"{one['name']}.sealed").read_bytes()
    opened = open_package(package, me, sender, told["info"].encode())
    content = bytes(i % 251 ^ i // 65536 for i in range(one["size"]))
    assert opened == (one["id"], one["key"], one["kind"], content), one["name"]
    print("ok", one["name"], one["kind"], len(package))
