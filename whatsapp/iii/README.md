# whatsapp, in iii

A part of the `whatsapp` worker written in the iii language. The Go worker in the folder above stays the one that is released.

```bash
./build.sh
iiic test .
```

90 of the 231 functions of the catalogue are here: Meta's Cloud API without commerce, flows and the tunnel. The webhook, the
settings and the page of the console are here too. It was never run against an engine, a database or Meta.

## What is not there

- Linked phones, all of it: every `whatsapp::…` function outside `whatsapp::cloud::…`, and the event `whatsapp::on-events`.
  They need the WhatsApp protocol, which is to be the worker `whatsapp-link`. The console's page shows them, and its calls fail.
- `cloud::messages::send_catalog`, `send_product`, `send_products`, `send_product_carousel`, `request_address`,
  `send_order_details`, `send_order_status`.
- `cloud::flows::*`, with the endpoint that answers encrypted requests of a Flow.
- `cloud::tunnel::*`.
- Meta's deliveries when `III_CONFIG_NAME` is not `whatsapp`. The path of that route cannot come from the settings yet. The
  worker logs an error at the start and answers 503.
- `whatsapp-migrate`. This worker refuses to start its store when an `inbox.db` of an older version is there, also when it was
  moved over already. The Go worker checks the fingerprint and goes on.
- The lock on the data folder, and waiting for the database at the start.
- `--manifest`, `--catalog`, `--collect-interface`, `--config`, `--local-config`, and `III_DISABLE_TRACE_PAYLOADS`.
- `whatsapp::on-config-change`. The language takes changes of the settings itself.

## What differs

- `operation_timeout_secs` counts for each request to Meta, and not for a whole operation of several. A delivery has no limit of
  8 seconds of its own.
- A webhook request without a readable body gets the error of the language, and not 400.
- The limits on the length of lists, and on texts inside of buttons and rows, are checked but not in the schemas.
- The answers of the account functions are described as JSON, without their fields.
- The fields of `whatsapp::cloud::on-events` have no descriptions yet.
- `cloud.flow_private_key` is checked by its PEM form only, and not for its 2048 bits.
