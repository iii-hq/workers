# whatsapp

## The language

1. **An observer whose path the settings name, for a function that takes a stream.** `observe(id, "http::on-request", to: receive, args)`
   refuses a target with a `Stream` parameter ("can not be called from outside"), and an observer at the top of a file takes only
   plain values.
   Smallest example: `observe("a", "http::on-request", to: receive, args: { path: p })` with `fn receive(request_body: Stream<String>, ..)`.
   Meanwhile: the path of the usual settings name is fixed (`open_routes` in `src/webhook.iii`). Blocks deliveries under other names.
2. **The bytes of a request body as they came**, for the signature. As `slack.md` 4. Meanwhile: `Stream<String>` joined.
3. ~~RSA-OAEP with SHA-256 and AES-128-GCM~~: in the language now. An envelope made elsewhere with a throwaway key opened, for PKCS 1
   and PKCS 8. `/home/user/lang/bin/iiic` is older than these: this folder checks with `iiic/target/release/iiic`.
4. **`where` on a list**: `type Ids = String[] where it.len() <= 10`. Meanwhile: `fit(..)` in code, so the schema lacks the limit.
5. **Defaults in a record type.** There now, and not used yet here. The settings under `cloud` are optional fields, and the schema does not show their defaults.
6. **A limit of time over several calls**, as a Go context. Meanwhile: each request has its own.
7. **A generic function over a function that gives nothing.** `const out = work()` refuses Unit for `T`. Meanwhile: `return true`.
8. **An answer for an unreadable request** instead of an error: `misread` can only throw. The webhook needs a 400 with a text.
9. **Reading an SQLite file**, for `whatsapp-migrate`. Meanwhile: the Go command stays.
10. **A long poll in a test.** `iiic test` lets the time of a played call run out before the test itself goes on, so a spawned loop over
   `whatsapp-link::next` cannot be tested to its end. Meanwhile: the test hands the events over itself.

## Needed of other workers

`whatsapp-link`, below. Nothing new of `database`, `http` and `configuration`, as far as their schemas tell. Nothing was tried
against them.

## The worker `whatsapp-link`

whatsmeow and nothing else. Nothing of it exists. The iii side is written for exactly this. It knows no archive, no limits and no
texts for people. Its errors are told to callers as they are. All ids are `whatsapp-link::<name>`. An address is text, as
whatsmeow writes it, and "" when there is none. Bytes are base64. A WhatsApp message is protobuf JSON with `UseProtoNames`.
Times are in milliseconds unless it says seconds.

Connection
- `open { device, database, namespace, dialect, device_name, device_platform, connect_within_ms, max_media_bytes }` -> `{ run, account?, lid? }`.
  `device` is the prefix of whatsmeow's tables (`wa_<hash>_`), the same as today. A new `run` ends an older one of the same device.
  It does not connect yet. `account` is missing for a phone that is not paired.
- `connect { run }` -> `{}`, or an error when there is no connection in `connect_within_ms`. No automatic first retry.
- `next { run, done, ok, wait_ms }` -> the next event, or null after `wait_ms`. `done` is the number of the last one that was handled,
  and `ok` whether WhatsApp may have its acknowledgement. Nobody may observe this function. A run that nobody asks for a minute is closed.
- `close { run, logout }` -> `{ unlinked: true | false | null }`: waits for calls that run. `false` when the logout was not confirmed, null when
  there was nobody to log out. Error `unknown_run` when there is no such run.
- `clear { device, database, namespace, dialect }`: deletes the rows of this device.
- `pair { run, phone, show_notification, client, client_name }` -> `{ code }`. Error `not_pairing` when not connected or already paired. Nobody
  may observe it.

Every other function takes `run`, and says "session is not connected" when it is not logged in.

Events: `{ number, kind, .. }`, numbers from 1, in order
- `qr { code, timeout_ms }`, with `code` "" when the codes are over; `connected`, `paired` `{ account, lid }`; `disconnected`; `logged_out`
- `failed`: PairError, ConnectFailure and ClientOutdated
- `message { message: M }`, M = `{ info: { id, chat, sender, sender_alt, from_me, group, addressing_mode, push_name, timestamp_ms }, message, is_edit,
  is_ephemeral, is_view_once, web: { duration, start, expiration, message } | null, quoted: { message, is_ephemeral, is_view_once } | null }`. `web` is of the
  SourceWebMsg, in seconds, `message` raw. `is_view_once` is any of the three. `quoted` went through `UnwrapRaw`.
- `history { messages: M[], titles: { <chat>: name }, progress }`: parts of at most 256 messages, and `progress` is null but in the last one
- `receipt { chat, message_ids, type }`, `group { group, joined, left, promoted, demoted }` with null for a list that is not there, `joined_group { group }`,
  `chat_presence { chat, sender, state }`

Messages
- `send { chat, message, id?, new_secret? }` -> `{ message_id, chat, sender, timestamp_ms, message_secret? }`. With `new_secret` it puts 32 random bytes into
  `messageContextInfo.messageSecret` and answers them.
- `send_peer { message }` -> `{ message_id }`
- `vote { chat, creator, message_id, secret, options }` -> `{ message_id, chat }`: keeps the secret when it has none; "poll secret does not match the
  stored message" when it has another; then `BuildPollVote` and `SendMessage`
- `mark { chat, sender, message_ids, type: read | played, timestamp_ms }`, `reject_call { creator, call_id }`
- `presence { presence }`, `chat_state { chat, state, media }`, `subscribe_presence { chat }`
- `change { change: { what, .. } }`, all over `SendAppState`: `pin`, `lock` `{ chat, on }`; `mute { chat, on, until_ms? }`; `archive { chat, on, range }`;
  `mark_read { chat, on, range }`; `delete { chat, delete_media, range }`; `clear { chat, delete_starred, delete_media, range }`;
  `star { chat, message_id, from_me, participant, on }`; `delete_for_me { .., delete_media, timestamp? }`; `label { label, name, color, deleted }`;
  `label_chat { label, chat, on }`; `label_message { label, chat, message_id, on }`; `contact { jid, full_name?, first_name?, on_primary }`; `push_name { name }`.
  `range` is a SyncActionMessageRange as protobuf JSON, or null. Index names and versions as in `native_chats.go`.

Media, with the transport of `native_media.go`: hosts, redirects, limits
- `upload { data, type }` -> `{ url, direct_path, media_key, file_sha256, file_enc_sha256 }`
- `download { path, type, sha256, key?, enc_sha256?, most_bytes }` -> `{ data }`

Groups. G = `{ id, name, topic, topic_id, owner, created, locked, announce, ephemeral, timer, approval, add_mode, is_parent, linked_parent, default_subgroup,
participant_count, participants: P[] }`, P = `{ jid, phone_number, lid, admin, superadmin, error?, add_request?: { code, expiration } }`. `created` and `expiration` in seconds.
- `groups {}` -> `{ groups: G[] }`, `group { group }` -> G, `create_group { name, participants, is_parent?, linked_parent? }` -> G, `leave_group { group }`
- `set_group { group, what, value }`: `name`, `topic { text, previous }`, `locked`, `announce`, `approval`, `timer` in seconds, `add_mode`
- `change_members`, `change_requests` `{ group, participants, action }` -> `{ participants: P[] }`, `requests { group }` -> `{ requests: { jid, requested }[] }`, in seconds
- `invite_link { group, reset }` -> `{ url }`, `invite_info { code }` -> G, `join_group { code }` -> `{ group }`
- `subgroups { group }` -> `{ groups: { id, name, default_subgroup }[] }`, `community_members { group }` -> `{ jids }`
- `link_group`, `unlink_group` `{ group, subgroup }` -> `{ code? }`: an IQError with a code is an answer, anything else an error
- `picture { jid, preview, existing_id, community }` -> `{ status: found | unchanged | not_found | not_authorized | rate_overlimit, id, url, direct_path, hash }`
- `set_picture { jid, data }` -> `{ id }`: "" removes it. Groups and one's own account.

People
- `other_name { jid }` -> `{ jid }`: PN for LID or LID for PN, "" when unknown
- `check_phones { phones }` -> `{ users: { jid, phone_number, registered, business }[] }`
- `user_info { jids }` -> `{ users: { jid, lid, status, picture_id, business, devices: Int[] }[] }`
- `blocked {}` -> `{ jids }`: `LIDs()` of the blocklist, `block { jid, on }`
- `privacy {}` -> `{ settings: { <category>: value } }`, `set_privacy { category, value }`, `set_disappearing { seconds }`, `set_about { text }`

Channels. C = `{ id, name, description, subscribers, verification, state, picture_url, preview_url, invite_code, role, created, mute: on | off | "" }`, `created` in seconds.
- `channels {}` -> `{ channels: C[] }`, `channel { channel }`, `channel_by_invite { code }`, `create_channel { name, description }` -> C
- `follow { channel, on }`, `mute_channel { channel, on }`, `watch_channel { channel }` -> `{ seconds }`, `react_channel { channel, server_id, emoji }` -> `{ message_id }`
- `channel_messages { channel, count, before }` -> `{ messages: { id, server_id, timestamp, type, message, reactions: { <emoji>: n } | null, views }[] }`, `timestamp` in seconds

## Looked at in the original

- `calls::reject` is documented to answer `{ requested }` and answers `{ applied }`.
- `communities::create` documents `create_general_chat` with the default true, and refuses it when it is true.
- A receipt in a channel or a status cannot be stored ("invalid inbox chat_id"), so it is never acknowledged and WhatsApp may send it again.
  The same in iii.
