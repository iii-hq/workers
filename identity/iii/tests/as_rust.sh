#!/bin/bash
# Stands where the Rust program was built, so that its own end-to-end tests run on this worker. `$2` is the engine's address.
workers="${III_WORKERS:?the folder of this repository}"
timeout 60 "$workers/http-client/iii/build/http-client" --url "$2" > http-client.log 2>&1 &
exec "$workers/identity/iii/build/identity" "$@"
