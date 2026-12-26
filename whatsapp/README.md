# whatsapp

Send and receive WhatsApp messages through iii functions using linked phones or the official Meta WhatsApp Cloud API. Pair accounts, inspect conversations and groups, send attachments and templates, and observe filtered events. An ADE page helps you configure and test each transport separately. The worker runs as a Go binary without Node.js or Chromium.

## Install

Install the worker into your existing iii Compose project:

```bash
iii call compose::add worker=whatsapp
```

Compose resolves the declared `database`, `configuration`, `http`, and `tunnel` dependencies, updates `worker-compose.yaml`, and starts the project. Dependency installation does not create the dedicated WhatsApp database or configure a Meta account. Configure storage before the worker's first successful start, as described under [Configuration](#configuration).

Release binaries support Linux and macOS on x64 and arm64. Windows is not supported. A development webhook tunnel needs no extra binary with tunnel's default `opentunnel` provider; cloudflared is needed only when tunnel is set to `provider: cloudflared`. Linked phones do not need a tunnel.

## Quickstart

Choose the transport that matches your account:

| Transport | Connect with | Use it for |
| --- | --- | --- |
| Linked phone | A QR code or phone pairing code | Named sessions, phone conversations, participating groups, and native events |
| Meta Cloud API | An existing WhatsApp Business Platform account | Official business messaging, approved templates, attachments, and webhook events |

Examples use the `default` namespace. Add `--namespace your_namespace` when the worker runs elsewhere. Replace the example recipient with a phone you control before sending.

### Linked phone

Create a session named `support`, start it, and link your phone. In ADE, open **WhatsApp → Linked phone → Connection** and scan the QR code from WhatsApp's **Linked devices** screen. Without ADE, follow the [pairing function walkthrough](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/native-api.md#pair-and-send).

Once the session reports `connected`, send a text message:

```bash
iii call whatsapp::messages::send_text --json '{
  "session_id": "support",
  "chat_id": "+15551234567",
  "text": "Hello from iii."
}'
```

Example result, with an illustrative message ID:

```json
{
  "chat_id": "15551234567@s.whatsapp.net",
  "message_id": "3EB0EXAMPLE",
  "recipient_fanout": null
}
```

Stopping a session preserves its credentials. Starting the worker does not automatically connect saved sessions. Native group operations require a connected session.

### Meta Cloud API

Configure your business account and webhook using the [Cloud setup guide](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/cloud-setup.md). Send a message from your test phone to the business number to open the customer service window, then reply through the official transport:

```bash
iii call whatsapp::cloud::messages::send_text --json '{
  "chat_id": "+15551234567",
  "text": "Hello from iii Cloud API."
}'
```

Example result, with an illustrative message ID:

```json
{
  "chat_id": "+15551234567",
  "message_id": "wamid.example",
  "status": "accepted",
  "message_status": null
}
```

`accepted` means Meta accepted the request. Delivery and read status arrive later through webhooks. Outside the customer service window, explicitly choose an approved template. Sends are attempted once; a timeout can leave the outcome unknown, so inspect the conversation before sending again.

## Configuration

Edit **WhatsApp → Configure worker** in ADE, or edit the worker's entry in the `configuration` service. The default entry ID is `whatsapp`; `III_CONFIG_NAME` selects a different one. Persisted entries use the configuration service's storage adapter, normally `data/configuration/<entry_id>.yaml`. In normal mode, the worker does not maintain a separate live configuration file.

### Configure storage first

Add a dedicated connection named `whatsapp` to the database worker's existing `databases` map. Keep unrelated entries intact:

```yaml
databases:
  whatsapp:
    url: sqlite:./data/whatsapp.db  # Path on the database worker's host
    pool:
      max: 1                     # Required by the WhatsApp storage adapter
```

The connection can be SQLite 3.41 or later (dedicated pool, max 1), PostgreSQL or MySQL. Ensure the parent directory exists and restrict access to the database: it contains linked-device keys and message archives. Restart WhatsApp after the database becomes available. Follow the [storage and migration guide](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/database-storage.md) for deployment permissions, backups, and existing data.

Set these fields on the WhatsApp worker:

```yaml
database:
  name: whatsapp                 # Connection in the database worker
  namespace: ''                  # Empty uses the WhatsApp namespace
data_dir: data/whatsapp-go        # Private session metadata directory
device_name: ''                   # Name in the phone's Linked devices; empty shows "Other device"
device_platform: desktop          # Platform type reported with device_name
max_inbox_messages: 10000         # Retained messages per archive
max_media_bytes: 16777216         # 16 MiB worker transfer limit
operation_timeout_secs: 30        # Deadline for subsequent operations
cloud:
  enabled: false                 # Linked phones need no Meta credentials
```

Native keys and both transports' archives persist through the database worker. Give each WhatsApp process a distinct `data_dir` and configuration identity; keep that identity and its namespace stable across upgrades. Limits and timeouts apply live; `database`, `data_dir`, `device_name`, `device_platform`, and `max_events` require a restart. `device_name` and `device_platform` reach WhatsApp only when a device pairs: an already linked device keeps its name and icon until it is unlinked and its QR code is scanned again. Before downgrading to a version without these keys, remove them from the configuration entry, since older versions reject unknown keys. Invalid reloads keep the last valid settings; `whatsapp::config-status` reports the outcome and pending restart fields. Changing the database target does not migrate existing data.

At startup the worker waits up to 10 minutes for a process that still holds the `data_dir`, such as the previous version during a rolling deploy, before failing with `data_dir is already in use by another WhatsApp Go worker`. It stays connected to the engine while it waits, and its functions register only once it holds the `data_dir`. The startup database check is retried for up to a minute while the database worker is unavailable.

Other fields and defaults are documented in the [configuration schema](https://github.com/iii-hq/workers/blob/main/whatsapp/config.schema.json).

### Configure Meta credentials

Under **Meta Cloud API**, enable the integration and enter the WhatsApp Business Account (WABA) ID, Phone Number ID, access token, app secret, and a verify token you choose. The verify token must match Meta's webhook settings. Phone Number ID is a Meta identifier, not the phone's digits.

With the [secrets worker](https://github.com/iii-hq/workers/blob/main/secrets/README.md) running, **Save to secrets** keeps the access token, app secret and verify token in its encrypted vault and saves only a `secret://NAME` reference in the configuration. See [secrets worker references](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/cloud-setup.md#secrets-worker-references).

You can supply these fields through the WhatsApp process environment instead:

```dotenv
WHATSAPP_CLOUD_ENABLED=true
WHATSAPP_CLOUD_BUSINESS_ACCOUNT_ID=123456789012345
WHATSAPP_CLOUD_PHONE_NUMBER_ID=123456789012346
WHATSAPP_CLOUD_ACCESS_TOKEN=your_access_token_here
WHATSAPP_META_APP_SECRET=your_app_secret_here
WHATSAPP_WEBHOOK_VERIFY_TOKEN=your_webhook_verify_token_here
```

Set actual credentials in your deployment environment or a private, uncommitted `env_file`. Defined variables override saved fields at runtime, including explicit empty values; values are never written back. Restart after changing the process environment. ADE shows overridden fields without revealing their values. See [environment configuration](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/cloud-setup.md#worker-environment-configuration) for precedence, Graph API version, and central environment references.

## Official Meta Cloud API

Use **Meta Cloud API** in ADE to check the connection, test text or templates, send attachments, and inspect the local Cloud archive. Configure a public HTTPS callback and subscribe the Meta app to the WABA and `messages` field. Local readiness does not prove remote authentication or webhook reachability.

For development, **Webhook setup → Start development tunnel** creates a callback URL through `tunnel`. Enable the HTTP worker's restricted webhook listener, install cloudflared on the tunnel worker's host (not needed when tunnel uses its `opentunnel` provider), and point its `webhooks` target at that listener. Copy the URL into Meta with the matching verify token; starting a tunnel does not register it with Meta. A cloudflared URL changes after a tunnel restart; an OpenTunnel URL stays the same. See the [webhook walkthrough](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/cloud-setup.md#development-webhook-url).

### Upload and send documents

Upload with `whatsapp::cloud::media::upload_document`, then reuse the returned `media_id` with `whatsapp::cloud::messages::send_document`. Markdown (`.md` or `text/markdown`) is rejected; explicitly choose a supported TXT or PDF file. The worker does not rename or convert it. Follow the [document upload and send examples](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/cloud-setup.md#upload-and-send-documents).

See [Cloud API coverage and contracts](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/cloud-api.md) for media, interactive messages, account management, Flows, and eligible group, calling, and commerce operations. Meta controls account eligibility and permissions. Cloud groups use their own IDs and functions, separate from native linked-phone groups.

## Event functions

The worker hosts two event sources. Each event is one call of the function, which returns the event, and iii delivers it to the function's observers. Both are private: only this worker calls them, and anyone may observe them. Neither takes args; observers select events with filters on the event's fields. The worker calls each function only while something observes it.

| Function | Args | Filter on | Event |
| --- | --- | --- | --- |
| `whatsapp::on-events` | none | `input.session_id`, `input.kind` | `{ session_id, sequence, kind, timestamp_ms, data }`: native session, message, receipt and group events |
| `whatsapp::cloud::on-events` | none | `input.kind`, `input.chat_id`, `input.sender_id`, `input.message_type`, `input.status`, `input.business_account_id`, `input.phone_number_id`, `input.field`, `input.event`, `input.group_id`, `input.participant_id` | `{ kind, business_account_id, phone_number_id, message_id, chat_id, sender_id?, message_type?, text?, status?, timestamp_ms, data, event_id?, field?, event?, group_id?, participant_id? }`: verified Cloud webhook events after persistence |

Delivery is best effort and not retried: target return values do not send replies. Set `namespace` on the observed source when the worker runs outside the observer's namespace; the target resolves in the observing worker's namespace, and observer metadata reaches the target as the call's metadata.

### Native events

Native kinds are `session.connected`, `session.disconnected`, `session.paired`, `session.failed`, `session.logged_out`, `pairing.qr`, `message.received`, `message.receipt`, `history.sync`, `group.updated`, `group.joined` and `chat.presence`. `pairing.qr` announces that a new QR code is available from `whatsapp::sessions::qr`; it does not carry the code. Observe one session's incoming messages; with `capture: ['output']` the target receives the Observed envelope and reads the event from its `output`:

```ts
iii.observe(
  {
    function_id: 'whatsapp::on-events',
    filters: { 'input.session_id': { $eq: 'support' }, 'input.kind': { $eq: 'message.received' } },
    capture: ['output'],
  },
  'automation::on-whatsapp-message',
)
```

Native event polling with `whatsapp::events::poll` reconciles a bounded in-memory event history. Read the [native event contract](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/native-api.md#functions-and-events) before observing.

### Cloud events

Kinds are `message.received`, `message.status` and `webhook.received`; an observer without a filter on `input.kind` receives all three. Clauses combine with AND, and `$in` lists alternatives. Observe incoming text messages from one contact:

```ts
iii.observe(
  {
    function_id: 'whatsapp::cloud::on-events',
    filters: {
      'input.kind': { $eq: 'message.received' },
      'input.chat_id': { $eq: '+15550000009' },
      'input.message_type': { $eq: 'text' },
    },
    capture: ['output'],
  },
  'automation::on-whatsapp-message',
)
```

Read the [observer walkthrough](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/cloud-setup.md#filtered-cloud-webhook-events) and [complete filters and payloads](https://github.com/iii-hq/workers/blob/main/whatsapp/cloud_events.md). Cloud deduplication is persistent, but events can still be lost; reconcile through the Cloud chats and messages archive.

### What the worker observes

| Function | Args or filters | Target |
| --- | --- | --- |
| `configuration::on-updated` | filters `input.id` (the configuration entry) and `input.event_type` `configuration:updated` | `whatsapp::on-config-change` |
| `http::on-request` | args `{ method: GET \| POST, path: /webhooks/whatsapp-cloud/<configuration ID>, public_webhook: true }` | `whatsapp::cloud::webhook::verify`, `whatsapp::cloud::webhook::receive` |
| `http::on-request` | args `{ method: POST, path: /webhooks/whatsapp-flows/<configuration ID>, public_webhook: true }` | `whatsapp::cloud::flows::endpoint` |
| `ade::ui::asset` | args `{ kind: script, path: whatsapp/page.js }`, `{ kind: style, path: whatsapp/styles.css }` | `whatsapp::ui-content` |
| `tunnel::on-changed` | filter `input.tunnel_id` `webhooks` | `whatsapp::cloud::tunnel::changed` |

Each observer stays pending until its provider runs; a refused observer is logged and the worker keeps serving its own functions.

### Functions nobody can observe

These functions carry a credential in their input or output. They are registered with `observable: false`, so observing them fails with `NOT_OBSERVABLE`; calling them works as for any other function. Every other function the worker registers is observable.

| Function | Credential |
| --- | --- |
| `whatsapp::sessions::qr` | output: the pairing QR payload |
| `whatsapp::sessions::pair_code` | output: the phone pairing code |
| `whatsapp::cloud::phone_numbers::verify_code` | input: the verification code Meta sent to the phone |
| `whatsapp::cloud::phone_numbers::register` | input: the two-step verification PIN |
| `whatsapp::cloud::phone_numbers::set_pin` | input: the two-step verification PIN |
| `whatsapp::cloud::webhook::verify` | input: Meta's `hub.verify_token`, which equals the configured verify token |
| `whatsapp::on-config-change` | input: the `configuration::on-updated` event, whose `new_value` holds the access token, app secret, verify token and Flow private key |

## Attention channel

The worker is also a channel for what needs the person (the control plane's "needs you"). `whatsapp::attention::deliver` and `whatsapp::attention::withdraw` answer only the control plane: the engine stamps the caller's worker id and name, and the worker accepts it only when `engine::workers::info` shows that same connection registering `control-plane::status`. An observer activation never passes. The control plane decides when to deliver and what goes; this worker carries it. Every project goes to the channel, every question carries its text and options, and only the chat the channel sends to answers: the item is named by the button id or by the message the answer quotes. The worker sends `sender {id, verified, label}` (the number; `verified` is the platform's proof, for the record only) and the chat it was given in (`given_in`).

- **Cloud API.** The item arrives as an interactive message with at most three buttons. Each button id is `iii:<item_ref>:<action>` (`iii:<item_ref>:answer:<n>` for the n-th option, sent to the control plane as `option_index`). More than three options, or a title too long for a button, arrive as numbered text, and the person replies with the number quoting the message. The webhook's `X-Hub-Signature-256` is verified before anything is read, and the sender is the message's `wa_id`. Free text answers a question when the person replies quoting the message.
- **Terminal wait.** An agent waiting in a terminal (`terminal_wait`) arrives with Approve and Deny buttons and the line "Reply to this message to answer in your own words." A button press is sent as approve or deny, and a quoted text reply as `answer` with `text`.
- **Window.** Cloud API messages need the 24-hour customer-service window, which opens with the destination's last message. `whatsapp::attention::status` returns `{ready, account, window: {open, until}}` (`account` is the Cloud phone number id); with the window closed `deliver` returns `{delivered: false, reason: "window_closed"}`. The window is kept in memory, so after a restart it is closed until the person writes again. The native mode has no window.
- **Native (linked phone).** The item arrives as text with numbered options. The person replies with a number (sent as `option_index`) or, for a question, their own words, quoting that message. The sender is the sender's JID. The worker sends from the first connected session.
- **Destination.** There is no pairing code. The manifest `pairing` is `message`: the first message the number receives while the channel has no destination (a message that answers nothing) is where the channel sends. The worker calls `control-plane::channels::pair {channel, sender: {id, label}, by, text}` with that chat (the `wa_id`, or the JID), the name the person gives themselves with their number (`Bob (+5511999990002)`) and the message, and answers "This chat now receives what needs you from <machine>. Answer its messages here." The person's Disconnect in the Console (`whatsapp::attention::connect {connected: false}`) makes the worker forget it at once, and no message connects another chat, also after a restart, until the person presses Connect: what anybody writes is a message for the person, and `/start` hears "The owner of this machine has to accept this chat first." After Connect the next message connects its chat. The control plane keeps the destination and the worker has it in memory: after a restart it learns it from the next delivery, or from the next message, whose chat does not take the channel from the one it sends to. A `wa_id` receives on the Cloud API, and a JID on the native session.
- **Another chat.** Once the channel sends somewhere, only the person changes it, in the Console. `/start` from another chat asks them, and that chat hears "The owner of this machine has to accept this chat first."; anything else it writes is a message for the person. When they accept it, or write a number in the Console, `whatsapp::attention::connect {sends_to}` moves the channel at once, and the new chat is told if WhatsApp lets the worker write there. On the Cloud API a number typed by hand must have written in the last 24 hours; on a linked phone it must have WhatsApp. The number and the hidden id (`@lid`) of one person are the same chat.
- **Refusals.** An answer from a chat the channel does not send to, on an old message too ("Nothing was changed: this chat can't answer that."), an item already closed ("This was already resolved."), an option that does not exist ("That answer does not fit this item. Nothing was changed.") or a failure ("That could not be applied. Try again.").
- **Withdraw.** A message cannot be taken back, so its buttons stay. When the item is resolved elsewhere the worker sends a closing line, "You answered <answer>." or "Answered on <place>.", and a later answer is told where the item was resolved. The worker remembers the last 256 deliveries and outcomes in memory only.

Messages sent through this channel are not stored in the inbox archive, and a refusal never names the item.

## Messages addressed to the person

The same manifest carries `inbound: {reply: "whatsapp::inbound::reply", sends_as}`. The worker reports each message people send the person to `control-plane::messages::received` (`why`, `where`, `text` up to 24 KiB, attachments by name only) and sends their answer back through `whatsapp::inbound::reply {thread_ref, text, in_reply_to?}`, which answers only the control plane. It answers `{message_ref, at}` or `{refused: {reason}}` with `reason` `window_closed` or `failed`. The worker never calls the agent. The chat that receives items is where the person answers them, so it is never reported.

- **Native (linked phone), `sends_as: person`.** A 1:1 chat from someone else is a `dm`. In a group only a message that mentions the person (`mention`) or quotes one of theirs (`reply`) is reported; `where` is `{kind: group, label: <group name>}`. The person's own message (`is_from_me`) in a thread already reported is reported as theirs (`from.me`, no `why`); the worker remembers the last 1024 threads in memory, and asks the control plane about one it does not know. `status@broadcast` and newsletters are left out. `thread_ref` is `<session>:<chat JID>`. The first message of a thread carries up to 10 earlier messages from the archive. The answer is `send_text`, or a reply that quotes the message in a group.
- **Cloud API, `sends_as: number`.** Everything written to the number is a `dm`, except from the chat that receives items, button presses and messages that quote an item, and group messages. `thread_ref` is `cloud:<wa_id>`. The answer is a text with `context.message_id` set to `in_reply_to`, and is refused with `window_closed` when the contact last wrote more than 24 hours ago. The last time each contact wrote is kept in memory (the last 1024): a contact not seen since the worker started is tried, and Meta's answer decides. When the Cloud API is enabled the manifest says `number`, otherwise `person`; it is read at start, so restart the worker after switching modes.

### What arrives while the machine is off

Once a control plane answered this worker, a message is confirmed only when the control plane took it. Without one, nothing here applies, nothing is kept, and nobody who writes gets an answer about linking.

- **Cloud API.** A webhook delivery is answered `200` only after the control plane took its messages, else `503`: Meta sends it again, for up to 7 days. A message already handled is not handled twice.
- **Native.** WhatsApp gives a message to a linked device once. The worker keeps it in `<data_dir>/.arrivals` (one private file each) until the control plane takes it, tries again every 1 to 30 seconds, in the order they came and also after a restart, and gives up after 14 days. What came while the device was off arrives when it connects.

## Graph API root

`cloud.api_base_url` replaces Meta's root (`https://graph.facebook.com`) for a local test double of the Graph API. Empty is Meta's. Because the access token is sent there, only two values are accepted: Meta's own root, and `http://` on a loopback host (`127.0.0.1`, `localhost`, `::1`, any port, no path) when the worker's **process** sets `WHATSAPP_ALLOW_LOOPBACK_API=1`. No configuration value can allow it. Anything else is refused at load and on every request.

## Limits and differences from OpenWA

Use this worker's typed functions and inspect their contracts with `iii call engine::workers::info name=whatsapp`. It is not an HTTP-compatible OpenWA deployment. The [native API boundaries](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/native-api.md#limits-and-differences-from-openwa) list unsupported operations and nullable metadata.

Archives contain captured messages, not a complete remote history. Media transfers use bounded bytes; arbitrary host paths and download URLs are not accepted. The worker does not transcode files, host call audio, or settle payments. Native protocol support depends on the unofficial whatsmeow client; Cloud support depends on Meta's account permissions and feature availability.

## Migration notes

Rust credentials are incompatible with whatsmeow. Use a fresh `data/whatsapp-go` directory and explicitly pair a new session; keep the old data for the Rust worker. Existing Go SQLite stores require an explicit migration to the database worker. Follow the [storage migration guide](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/database-storage.md#migrate-existing-go-storage) before upgrading an existing account.

## Further documentation

Find task-specific details in these guides:

- [ADE setup, test results, archives, and draft behavior](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/ade.md)
- [Cloud credentials, webhooks, documents, and event observers](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/cloud-setup.md)
- [Linked-phone pairing, functions, and events](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/native-api.md)
- [Database storage and migration](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/database-storage.md)
- [Build from source, offline validation, and local SDK development](https://github.com/iii-hq/workers/blob/main/whatsapp/docs/development.md)

## License

Apache-2.0. See the [repository license](https://github.com/iii-hq/workers/blob/main/LICENSE).
