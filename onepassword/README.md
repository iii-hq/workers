# onepassword

Keeps the values of the [`secrets`](https://github.com/iii-hq/workers/tree/main/secrets) worker in a 1Password vault. With `secrets` set to use it, every new `secret://NAME` is one item in that vault, where you can see it and who may reach it. Everything else stays as it is: `secrets` keeps the names and who may read each value, and every worker goes on asking `secrets`.

## Install

```bash
iii call compose::add worker=onepassword worker=secrets
```

## Quickstart

1. In 1Password, make a vault for these values, and a [service account](https://developer.1password.com/docs/service-accounts/) that may read and write items in **that vault only**.
2. Put the account's token in a file only you can read, and name the file in the worker's environment as `OP_SERVICE_ACCOUNT_TOKEN_FILE`. `OP_SERVICE_ACCOUNT_TOKEN` takes the token itself. Never write the token into a compose file you commit.
3. Say which vault it is, by name or id, in the worker's configuration entry (`<namespace>-onepassword` under Compose):

   ```bash
   iii call configuration::set --json '{"id":"default-onepassword","value":{"vault":"iii secrets"}}'
   ```

4. Ask whether it works:

   ```bash
   iii call onepassword::status
   # {"token":true,"vault":true,"reachable":true,"reason":"ok","checked_at":"2026-12-27T14:00:00.000Z"}
   ```

5. Point `secrets` at it, in its own configuration entry:

   ```yaml
   backend:
     provider: worker
     worker: onepassword
   ```

From now on a new secret goes to 1Password. If the first one fails although `status` says `ok`, the service account may read the vault and not write to it. **Secrets you already have stay where they are:** to move one, delete it and set it again.

## Configuration

```yaml
vault: ""   # the vault that keeps the values, by name or id
```

A change applies to the next call. The worker reads and deletes items only in this vault, so secrets kept in another vault before cannot be read until you change it back.

| Environment | |
| --- | --- |
| `OP_SERVICE_ACCOUNT_TOKEN` | The service account's token |
| `OP_SERVICE_ACCOUNT_TOKEN_FILE` | A file with the token on its first line, used when the variable above is empty. The file, with mode `600`, and the folder it is in must belong to the worker's user, and nobody else may write to that folder |

Both are read again for every call, so a new token needs no restart when it comes from the file. The token can't be a `secret://` reference: it opens the vault those are kept in.

## What is in the vault

Each value is a Password item. Its title is the secret's name, and it carries the tag `iii-secret`. The worker reads and deletes only items with that tag and that title, and never touches your own.

- **Change a value with `secrets::set`,** not in 1Password. A value edited in 1Password is handed out at the next resolve, but no worker is told that it changed, and the hint `secrets` shows stays the old one.
- **Leave the title and the tag as they are.** Without them the worker no longer takes the item for that secret.
- **Every change makes a new item.** The old one is deleted once `secrets` has saved the new one, so a write that fails never costs you the value you had. An item nobody uses can stay behind when a deletion fails or a write takes too long, and on Windows after every change ([why](https://github.com/iii-hq/workers/tree/main/secrets#worker-backends)). It can be deleted by hand.

## When it doesn't work

`onepassword::status` says why in `reason`:

| `reason` | What to do |
| --- | --- |
| `token_missing`, `token_file_exposed` | Set the token, or fix the owner and mode of the file and of the folder it is in |
| `auth_failed` | 1Password refused the token. Make a new one |
| `vault_not_set`, `vault_not_found`, `vault_ambiguous` | Set the vault. With two vaults of one name, use the id |
| `permission_denied` | Give the service account read and write access to the vault |
| `rate_limited` | Wait. 1Password limits a service account [per hour and per day](https://developer.1password.com/docs/service-accounts/rate-limits/). Until then the worker doesn't ask again |
| `unreachable` | 1Password doesn't answer |

`checked_at` says how old the answer is: "ok" lasts ten minutes, anything else is looked at again after a minute. Looking costs requests too, so there are 20 looks at once and one more every five minutes. After that the last answer is repeated, and `next_check_at` says when 1Password may be asked again. `unreachable` without `checked_at` means that it hasn't been asked yet.

**While 1Password can't be reached, neither can the values in it.** The worker keeps no copy. `secrets` asks for a value each time a worker resolves it, and each time is one request against those limits. **Once the day's limit is reached, no secret in the vault can be read until the next day,** and all requests of your 1Password account count towards it.

**Keep nothing else in this vault.** Whoever runs commands as the worker's user can read the token file, and that includes an agent with a shell. The token opens everything in the vault.

**Who gets a value.** Only the worker named `secrets` in the same namespace is answered. As everywhere in iii, that is as strong as the engine's worker names are.
