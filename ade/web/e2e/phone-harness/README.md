# Phone harness

The real `App` and its real client and backend, over an engine that lives in
the page's memory. All of the chat works with made-up data: no engine, no ADE
worker, nothing leaves the page.

```sh
# from ade/web; HMR follows your edits in src
pnpm exec vite --config e2e/phone-harness/vite.config.ts

node e2e/phone-harness/shot.mjs /tmp/chat.png --scene chat --theme dark
```

Open <http://127.0.0.1:4190/?scene=chat&theme=dark>.

| In the address | |
| --- | --- |
| `scene` | One of the scenes below; `list` without it |
| `theme` | `light` or `dark` |
| `chat` | Opens this conversation: an id of `demo.ts`, such as `hero-sizes` |
| `speed` | How fast an answer is written; `10` is ten times faster |
| `keep=1` | Keeps the browser's storage of the last load; without it every load starts clean |

## Scenes

`list` `chat` `new` `working` `queue` `permission` `permission-edit`
`permission-folder` `permission-function` `question` `plan` `limit` `side`
`context` `long` `empty` `offline` `nomodel` `noharness`

What an agent stops for: `needs-command` `needs-script` `needs-edit` `needs-many`
`needs-message` `needs-trust` `needs-answer` `needs-done` `needs-grants`
`needs-side`

More, for one part of the chat each, are in the `scenes-*.ts` files; the
console's `__PHONE_HARNESS__.scenes` lists them all.

Sending a message in any of them plays a scripted answer: thinking, three
calls, then text. A message sent meanwhile waits in the queue, and stop works.

To add one, write a patch over the demo's world in `scenes.ts`:

```ts
'described': {
  about: 'A conversation with a description',
  open: 'hero-sizes', // or 'list', or 'new'
  patch(world) {
    const chat = world.sessions.get('hero-sizes')
    if (chat) chat.meta.description = 'Four widths, AVIF first'
  },
},
```

## Pictures

`shot.mjs <out.png>` prints the page's errors, the controls a finger can hit in
less than 44×44 px, and whatever makes the page scroll sideways.

| Option | |
| --- | --- |
| `--scene`, `--theme`, `--chat`, `--speed` | As in the address |
| `--size 390x664` | Below 720 px wide it is a touch phone at 2×, above it has a mouse |
| `--touch` | A touch screen at any width: a folding phone open on its side is `--size 951x585 --touch` |
| `--do <step> <step> …` | Done in order before the picture |
| `--wait 500` | Milliseconds before the picture |
| `--asked` | Also lists the functions the app asked for and this engine lacks |
| `--all <folder>` | Every scene, at 390×664 and 1440×900 |

Steps: `click:<aria-label or text>`, `css:<selector>` (a click),
`type:<text>`, `press:<key>`, `long:<text>` (a long press),
`scroll:<selector>:<dy>`, `wait:<ms>`. A click takes the exact name first, then
a part of it. On a phone the context panel opens with `"click:Context, "`. Put
steps after the other options:

```sh
node e2e/phone-harness/shot.mjs /tmp/sent.png --scene chat \
  --do "css:[contenteditable=true]" "type:Is the cap right?" "click:Send message" "wait:2000"
```

"src is broken right now" means that `src` does not load at all, usually
because somebody is in the middle of an edit. It has tried for half a minute by
then; the error under it names the file.

## Files

- `engine.ts`: calls, observers and the connection, as the engine does them.
- `functions.ts`: the functions, over the state in `world.ts`. One that is
  missing fails as it does on an engine without it, and is logged once.
- `demo.ts`, `transcripts.ts`, `pictures.ts`: the demo's data.
- `turn.ts`: the scripted answer, stop and the queue.
- `boot.ts`, `main.tsx`: put the scene's engine in place, then mount the app.

The question card and the context meter come from `harness/ui`, built from its
source on each load.
