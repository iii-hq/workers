#!/bin/bash
# Stands where the Rust program was built, so that its own end-to-end tests run on this worker. `$2` is the engine's address.
workers="${III_WORKERS:?the folder of this repository}"
exec "$workers/identity/iii/build/identity" "$@"
