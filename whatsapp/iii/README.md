# whatsapp, in iii

A part of the `whatsapp` worker written in the iii language. The Go worker in the folder above stays the one that is released.

```bash
./build.sh
iiic test .
```

All 231 functions of the catalogue are here, with the two event sources, the webhook, the endpoint of Flows, the settings and the
page of the console. The 117 functions for linked phones need the worker `whatsapp-link`, which does not exist yet: until then
they check what they are given, and `sessions::start` fails with a clear error. Nothing was ever run against an engine, a
database, Meta or a phone.

## What `whatsapp-link` is

The WhatsApp protocol and nothing else: connections, encryption, the keys of each phone in the same tables as before. It is not
among the dependencies in `iii.worker.yaml`, since the registry does not have it. What it must see to, since only it can:

- media only from and to WhatsApp's own hosts over HTTPS, at most 5 redirects, and no more bytes than it is told
- an event is acknowledged to WhatsApp only after this worker said that it was stored
- `next` and `pair` carry pairing codes, so nobody may observe them

## What is not there

- `whatsapp-migrate`. iii cannot read the SQLite file of an older version. Use the Go command: the tables and their names are
  the same, and this worker checks the fingerprint that it left.
- Meta's deliveries when `III_CONFIG_NAME` is not `whatsapp`. The path of that route cannot come from the settings yet. The
  worker logs an error at the start and answers 503.
- Waiting for the database at the start.
- `--manifest`, `--catalog`, `--collect-interface`, `--config`, `--local-config`, and `III_DISABLE_TRACE_PAYLOADS`.
- `whatsapp::on-config-change`. The language takes changes of the settings itself.

## What differs

- `operation_timeout_secs` counts for each request to Meta or to `whatsapp-link`, and not for a whole operation of several.
  A delivery has no limit of 8 seconds of its own.
- A session's archive is opened when it is first needed, and not at the start. What is wrong with it is told then.
- A connection whose `whatsapp-link` stays silent for six attempts becomes `failed`.
- A new or deleted phone keeps its calls apart by turns. `whatsapp-link::close` waits for calls that still run.
- `calls::reject` answers `{ applied }`, as the Go worker does. The catalogue says `{ requested }`.
- A webhook request without a readable body gets the error of the language, and not 400.
- The limits on the length of lists, and on texts inside of buttons and rows, are checked but not in the schemas.
- The answers of the account functions are described as JSON, without their fields. So are pictures, and fields that are always null.
- The fields of the two event sources have no descriptions yet.
