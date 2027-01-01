---
name: onepassword
description: >-
  Keeps the values of the secrets worker in a 1Password vault. Reach for it
  when secrets should live in 1Password, or when a secret:// reference stopped
  resolving and its value is kept there.
---

# onepassword

The secrets worker can hand its values to another worker to keep. This one
keeps them in a 1Password vault, one item for each secret, as a service
account. Nothing changes for whoever uses a secret: names, access and
references stay with the secrets worker.

A person sets it up: the service account's token comes from the worker's
environment, and the vault from its configuration entry.

## When to Use

- A person wants iii's secrets in 1Password instead of the local vault file.
- `secrets::resolve` answers `SECRET_BACKEND_UNAVAILABLE` or `BACKEND_ERROR`
  and `secrets::list` shows `onepassword` as the secret's backend.

## Boundaries

- It never hands a value to an agent. Setting, changing and deleting a secret
  goes through the secrets worker.
- It is not a way to read other 1Password items, logins or one-time codes.
- It does not move secrets that already exist.

## Functions

- `onepassword::status` — whether the vault can be reached, and if not, why.
