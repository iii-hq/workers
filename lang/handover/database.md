# What `database` needs from the language

## 1. SQLite (blocks every SQLite connection, and the default one)

All of it stands behind `src/sqlite_file.iii`:

```
lite_open(path, rules): LiteLink        // creates the file; the folder above it exists
lite_close(l)
lite_rules(l, rules)                    // changes what the next statements may do
lite_run(l, sql, params, most): LiteAnswer { columns, rows, changed, reads_only, more }
lite_last_id(l): Int
lite_is_free(l): Bool                   // no transaction is open on it
```

What the worker counts on:

- `columns` with the declared type of each one, and every value as JSON: whole numbers, floats, texts, null, and blobs as base64.
- `reads_only`: what `sqlite3_stmt_readonly` says of the prepared statement. `most: -1` prepares a statement and does not run it.
- Only the first statement runs, and a second one in the same text is an error.
- Opening without creating the file, for `testConnection`, which must leave nothing behind.
- A busy timeout of 5 s. The extended error code with the message.
- An authorizer, or the three sets of rules in `LiteRules`: reading refuses ATTACH, every write and the pragmas that write. Writing refuses ATTACH, and the limit for attached files is 0.
- `PRAGMA query_only`, `foreign_keys = ON`, `journal_mode`, and the double-quoted-string setting off (`SQLITE_DBCONFIG_DQS_DML` and `_DDL`).
- A way to stop a statement at a deadline (`sqlite3_interrupt` or a progress handler).
- For `capture: native`: a wake-up when the file or its `-wal` changes, or else `PRAGMA data_version` in a loop, which the worker does now.

## 2. SSH tunnels

`through_tunnel(entry, material)` in `src/applied.iii` stands for it. Needed: a connection to `host:port` as `user` with a password or a private key (OpenSSH or PEM, RSA, ECDSA or Ed25519, with a passphrase), the SHA-256 fingerprint of the server's key before anything is sent, keep-alive, and a `direct-tcpip` channel that reads and writes like a `Connection`.

## 3. TLS settings

```
c.secure(host)                                            // today
c.secure(host, trust: pem, system: false, name: false, cert: pem, key: pem)   // needed
```

For a private CA, for a client certificate, for only that CA, and for "the chain is checked and the name is not" (`require`, `prefer`, `verify-ca`). `check_tls` refuses such entries until then.

## 4. RSA with OAEP and SHA-1

`caching_sha2_password` and `sha256_password` of MySQL without TLS: the password is encrypted with the public key that the server sends (`with_public_key` in `src/mysql.iii` throws until then).

## 5. Small ones

- SASLprep for SCRAM passwords outside of ASCII. A password with such signs goes out as it is written.
- `joins` can refuse an observer, but an observer can not be refused later, when the settings have changed.
- A parameter that is a list or a text that holds one has no type but `Json`, so the schema says nothing.

## 6. Faults in the compiler

After a pattern that looks into an `Option<Json>`, a later `Some(v)` gives `v` in its inner form:

```
fn f(x: Json?): Json? = x ?> { Some(Text(s)) => s.json(), Some(v) => Some(v), None => None }
f(Some([1]))    // Some({"List":[1]}) and not Some([1])
```

The worker takes the value out first and matches then. Everything else that matches this way should be looked at.

`iiic test` stops with SIGSEGV when it tries the law `idempotent` of `list_databases`, which has no parameters. Called from a test block, it is fine.
