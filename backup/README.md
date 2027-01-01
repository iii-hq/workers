# backup

Encrypted, incremental [restic](https://restic.net/) backups of a Compose project, taken while it runs. Every new snapshot is restored into a temporary directory and its SQLite databases are checked before older snapshots are pruned, so a backup that reports success has been read back once. The worker never restores over a running project.

## Install

```bash
iii call compose::add worker=backup worker=secrets worker=cron
```

If the project does not use the `storage` worker, say so at its entry in `worker-compose.yaml`, or every backup is refused with `STORAGE_NOT_RUNNING`:

```yaml
  backup:
    environment:
      BACKUP_OMIT_STORES: '["storage"]'
```

Then restart the project with `iii call compose::restart`. Take it out again when you add `storage`, or its objects are not backed up.

The worker needs a Unix host with restic 0.18.1 or newer on `PATH`, or its path in `BACKUP_RESTIC`. It also needs the `secrets` worker set to keep new secrets in [another worker's store](https://github.com/iii-hq/workers/blob/main/secrets/README.md#worker-backends), so that the repository password survives the loss of this machine. That worker serves `<worker>::secrets::put`, `get` and `delete` for your password manager or cloud secret store; this repository does not include one. Without it, backups fail before anything is written to the repository. A secret stays in the store it was created in, so after such a failure delete `BACKUP_REPOSITORY_PASSWORD` once the store is set up, then try again. Keep the default vault and key file paths, or every backup fails. A vault whose key comes from `III_SECRETS_KEY` is not supported: there is no key file to keep a copy of, and every backup fails. Add `.backup/` to `.gitignore`: during a run, and between `backup::prepare` and `backup::finish`, it holds a copy of the project that is not encrypted.

## Quickstart

With both workers set up as above, take a backup and check its restore. The call answers when both are done:

```bash
iii call backup::run --timeout-ms 1800000
```

```json
{
  "running": false,
  "local_only": true,
  "last_attempt": 1798106400,
  "last_backup": 1798106400,
  "last_verified": 1798106412,
  "bytes": 48210944,
  "snapshot": "5f0c…",
  "checkpoint": 0,
  "coordinated_snapshot": "",
  "coordinated_stores": [],
  "repository_id": "9b1e…",
  "checkpoint_ms": 0,
  "left_out": [],
  "rehearsal": false,
  "failure": null,
  "schedule_problem": null
}
```

Times are Unix seconds. `last_backup` is when the files were copied. The backup continues if the caller stops waiting; `backup::status` gives the same answer at any time. `backup::rehearse` restores and checks the recorded snapshot again. It updates `last_verified` and leaves the failure of a newer backup in place, so check the age of both `last_backup` and `last_verified`.

A call that fails answers with a code and a sentence that says what failed and what to do, for example:

```text
EXTERNAL_STORE_REQUIRED: the secret BACKUP_REPOSITORY_PASSWORD is stored on this machine and would be lost with it; set `secrets` to keep new secrets in another worker's store, delete BACKUP_REPOSITORY_PASSWORD, then try again
SOURCE_UNREADABLE: cannot copy data/orders/app.db; check that the worker may read it and that BACKUP_HOME has space (permission denied)
```

`failure` in the status keeps the same text for the last backup or restore check, also for the daily one, and the worker writes it to its log. It names files and secrets, and never holds a secret's value or what restic printed.

The first run creates the secret `BACKUP_REPOSITORY_PASSWORD`, which only this worker may read. The worker also stores the master key of the project's secrets vault, encrypted, as `BACKUP_VAULT_<vault_id>`. Neither the key nor the password is part of a snapshot.

## Configuration

```yaml
destination: local   # a folder on this disk, or an approved restic address
daily_at: "03:00"    # local 24-hour time; empty disables automatic backups
keep_days: 14        # days to keep a snapshot of; the last three of each kind always stay
```

A `local` copy shares the disk with the project and is lost with it. Any other destination must be listed exactly in the `BACKUP_DESTINATIONS` JSON array in the worker's environment. Use `sftp:user@host:/path` with noninteractive SSH and a known host key, or `s3:https://host/bucket/prefix` with the secrets `BACKUP_ACCESS_KEY_ID` and `BACKUP_SECRET_ACCESS_KEY`. Create both after the store is set up, with `backup` as their only consumer. Use single-line keys of up to 200 letters, digits or characters from `+/=._-`. Never put credentials in an address.

The host sets the rest in the worker's environment. No setting or function can change it. Compose reads a changed `worker-compose.yaml` only when the whole project restarts (`compose::restart` without a `container`):

| Variable | Default | Meaning |
| --- | --- | --- |
| `BACKUP_HOME` | `.backup` in the project | Private directory (mode 0700) for staging, status and the local repository. The worker owns its contents. |
| `BACKUP_RESTIC` | `restic` on `PATH` | The restic executable. A relative path starts at the project. |
| `BACKUP_DESTINATIONS` | `[]` | JSON array of approved repository addresses. Use one repository per project. |
| `BACKUP_EXTRA` | `{}` | JSON map of a label to an absolute path to back up as well. Each must hold at least one file, be outside `BACKUP_HOME` and not be a link itself. |
| `BACKUP_OMIT_BUCKETS` | `[]` | JSON array of local storage buckets to leave out, by their directory names in `data/storage/buckets`. |
| `BACKUP_OMIT_STORES` | `[]` | JSON array of `state`, `queue` and `storage`: those that this project does not use or that keep their data elsewhere. `storage` leaves out all of `data/storage`, and `left_out` in the status then names it if that folder exists. For the other two see [Include state and queue](#include-state-and-queue). |
| `BACKUP_PREPARE` | none | Absolute path of an executable to run before each online copy. |

Each restic command, and the `BACKUP_PREPARE` executable, may take up to 12 hours. A first upload that needs longer fails. Stopping the worker during a backup ends both and removes the copies made so far. If that takes longer than five seconds, or after a crash, the next start removes them. What the executable started ends when it does, or when the worker ends or crashes, unless it moved to a process group of its own. So the executable has to wait for its export. The creation of a new repository is not interrupted. A copy prepared for a coordinated snapshot stays, so that `backup::finish` can be tried again. If the machine fails while restic creates the repository, every backup fails from then on: delete the unfinished repository, which holds no snapshot yet.

## What a snapshot holds

The worker stages `worker-compose.yaml`, the optional lockfile, `config`, `skills`, `agents` and `data`. Keep credentials outside these directories. Back up environment settings separately. The worker skips names ending in `.key`, `.tmp` and `-token`, except among the files that people gave to a worker (see below). A file or stored object that is created, moved or deleted during the copy may be missing. A stored object that is replaced is kept, in its old or its new version. One whose data file is lost fails the run. Relative links to something else in the snapshot are kept as links. Any other link fails the run, because a restore would lack what it points to, except the ones a browser left in its profile. Sockets and pipes are left out. Objects are read from `data/storage`. The thumbnails in `data/storage/thumbnails` are left out: `storage` makes them again, and they would show pictures of omitted buckets. The worker asks `storage` for its folder before each copy and refuses if that is another one, unless `BACKUP_OMIT_BUCKETS` names all its local buckets. What counts is the folder that `storage` uses, also when its settings name another that it could not change to. If `storage` does not run, every backup is refused with `STORAGE_NOT_RUNNING`, unless `BACKUP_OMIT_STORES` names it: a `storage` that is down cannot be told from one that the project never had. A file named `.db`, `.sqlite` or `.sqlite3` that is not an SQLite database fails the run. A database not in WAL mode whose program was killed in the middle of a write can fail the run too, until that program opens it again. So does one with an index on a collation that its program defines, because the restore check cannot read that index.

The profile of a running browser, such as `data/browser/profile` of the `browser` worker, is left out too, because Chromium locks its databases. `left_out` in the status lists such profiles, by their path in `data`. To back up its logins, close the browser first. One that crashed leaves its lock behind, so start it and close it again.

Each SQLite database is copied as it is at one moment. One that is not in WAL mode accepts no writes until its copy is done. The temporary checkouts of `stories` are left out.

Files that people gave to a worker are copied byte for byte and never opened as a database, so one that a program has open there can be copied in the middle of a write. In `data`, these are `storage`, `session-manager/attachments`, `chat-server/files`, `chat-client/*/files`, `canvas/*/assets`, `canvas/*/objects`, `stories/*/files`, `shell/turns/objects`, `iii-cloud/runs/*/left`, `tailscale/files` and `browser/downloads`. A worker that keeps such files in another folder of `data` gets no exception: a damaged database that somebody shares there fails the run. The recordings of `browser` are backed up too, and can add gigabytes. Allow disk space for both staging and an isolated restore.

Use `BACKUP_PREPARE` with `BACKUP_EXTRA` for a database server: the executable writes a complete, immutable export, such as a PostgreSQL base backup with its archived WAL, and the export is backed up. Never point `BACKUP_EXTRA` at live PostgreSQL data. The worker checks restored files and SQLite databases. Replaying WAL remains a separate restore drill.

### Objects in another folder

`STORAGE_MOVED` means that `storage` has a `data_dir` other than `data/storage`. It keeps all its objects in the folder `buckets` there. To move them back:

1. Stop the project.
2. Move `buckets` out of the `data_dir` in use, to a place outside `data`.
3. If there is still an old `data/storage/buckets`, move it to another place outside `data`. Its objects are out of date.
4. Move the folder of step 2 to `data/storage/buckets`. It must take that place, not lie inside it. Create `data/storage` first if it is missing.
5. Remove `data_dir` from the settings of `storage` in `config/<entry>.yaml`. The error names the entry.
6. Start the project, look at your buckets, and run a backup.

## Include state and queue

The daily backup is an online one. The worker observes `cron::on-tick` of the `cron` worker with `backup::on-schedule`, and follows a change of `daily_at` at once. `cron` counts in UTC, so where clocks change it ticks at both times, and the worker takes the one that is `daily_at` on this computer. A day is skipped if the project does not run then, the worker is busy or the clocks jump over that time. The day on which this computer moves to another time zone can be skipped too. `schedule_problem` in the status says what keeps it from running, for example that the `cron` worker is missing. Online backups leave out `data/state` and `data/queue`. For a recovery point that includes them, call `backup::prepare` before a planned shutdown. After a clean stop, before writers restart, run the worker's own binary as `.iii/workers/backup/backup --checkpoint` in the project directory, with the same environment as the worker. Nothing runs it for you. It copies state and queue, except those named in `BACKUP_OMIT_STORES`, and vault records and consumes the preparation once. Start the checkpoint within 30 minutes of preparation. Call `backup::finish` after startup to verify and retain the coordinated snapshot. Only the default file stores under `data/state` and `data/queue` are captured at shutdown. Without one of these folders, `backup::prepare` and the checkpoint refuse. If the project does not use that worker, or keeps its data elsewhere, such as in Redis, name it in `BACKUP_OMIT_STORES` and back that data up another way. Do so too when you move a store, because its old folder stays behind and would be taken for the current one. `coordinated_stores` in the status, and `checkpoint.json` in the snapshot, say which of the two it holds. Databases, objects and other files reflect the earlier online copy. There is no common transaction across stores. The host controls shutdown. The worker never restarts the engine.

The preparation reserves the staging directory. Retry a failed finish with the same destination. Until the checkpoint is finished, daily backups fail. A preparation without a checkpoint stops blocking them after 30 minutes. To drop one earlier, or a checkpoint you will not finish, run the same binary with `--disarm` to discard the staged copy. Ordinary online backups and completed snapshots clear staging. `backup::status` reports `coordinated_snapshot` and `checkpoint` separately from the latest online run. A new destination starts without a coordinated recovery point.

## Restore

On an isolated machine obtain the repository password directly from the external backend. Run `restic -r REPOSITORY snapshots`, then `restic -r REPOSITORY restore SNAPSHOT --target EMPTY_DIRECTORY --verify`. Use a snapshot tagged `iii-coordinated` for state and queue. Snapshots tagged `iii-online` omit them. One tagged `iii-unverified` was not restored successfully, so do not rely on it. The next successful backup drops it. Verify the restored databases before starting any workers. To recover the vault key, read the secret `BACKUP_VAULT_<vault_id>` from the external backend too, and pipe the password and its value, on a line each, to `backup --recover-key VAULT_JSON EMPTY_KEY_DIR`. The directory must be private. The worker refuses to overwrite a key. The `secrets` worker reads it from `~/.config/iii/secrets`. Restore the external backend's access separately. Reconcile external references that changed after the snapshot before accepting writes.
