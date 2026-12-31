# @iii-dev/native-ui-docs

The native-ui documentation site, served at `iii.dev/components` (Next.js, `basePath: '/components'`). A page per
catalogue component with live examples, its props, events and slots; the icons; the protocol and catalogue reference;
the `iii` API; a gallery of dashboards; our own workers' apps, running; a playground where an agent builds a screen in
the visitor's browser; and a Markdown version of every page for agents.

Private to this repository (not published).

## Run

```sh
pnpm --filter @iii-dev/native-ui-docs build   # builds every example with buildNativeUi, then next build
pnpm --filter @iii-dev/native-ui-docs start   # http://127.0.0.1:4920/components (PORT and HOST override)
pnpm --filter @iii-dev/native-ui-docs dev     # the same address, with hot reload
pnpm --filter @iii-dev/native-ui-docs build:static   # what iii.dev serves, in dist/
pnpm --filter @iii-dev/native-ui-docs typecheck
pnpm --filter @iii-dev/native-ui-docs test
```

## How it is published

iii.dev/components is static files, like the rest of iii.dev and its docs: the same S3 bucket, behind the same
CloudFront. Nothing here runs on a server.

- A push to `main` that changes the site and passes its CI job starts `deploy-website.yml` of iii-hq/iii
  (`native-ui-docs-publish` in `ci.yml`). That workflow runs `build:static` on this repository's `main` and uploads
  `dist/`.
- iii.dev's edge maps `/components/<page>` to `components/<page>.html`, and sends the Content-Security-Policy of
  `/components/playground` and `/components/lab/*`. Both are in `infra/terraform/website` of iii-hq/iii. **A change to a
  header or a rewrite in `next.config.ts` has to be made there too.**
- Vercel builds a preview for each pull request, and serves no visitor.

## How it is made

- **Examples** are native-ui apps in `examples/<id>.tsx` (namespace `docs`), listed in `examples/manifest.ts` with
  the component or topic they illustrate. `scripts/build-examples.mjs` bundles each with the SDK's `buildNativeUi`
  (smoke run included) into `public/bundles/<id>.js`, and writes `src/generated/examples.json` (each one's source,
  catalogue and hash). Their engine calls and observed functions are fakes in `src/lib/fixtures.ts`.
- **Workers** (`/workers`) are the native-ui apps of eight workers, built from their own folders by
  `scripts/build-workers.mjs` into `public/workers`, over the made-up world each one's tests use (`showcase/`). A change
  to one of those folders runs this package's CI job (`NATIVE_UI_DOCS_WORKERS` in
  `.github/scripts/discover_changed_workers.py`).
- **The look** is the iii app's onboarding: flat fields of colour (`.h-*` in `globals.css`), pixel type for titles, and
  the figures of the mark (`src/components/figure.tsx`), whose eyes follow the pointer. A group of components has one
  colour everywhere (`src/lib/look.ts`).
- **Previews** run those bundles with `@iii-dev/native-ui-web` in a Web Worker, compact (phone width) or wide, in the
  page's theme. They start as they near the screen.
- **What the web host doesn't draw** (`WEB_MISSING` in `src/lib/catalog.ts`: eight types of catalogues 5 and 6): an
  example of those catalogues shows its source and a line saying the iii app draws it, with no live preview, unless
  `DRAWN` in `src/lib/examples.ts` names it. Those types' cards are static thumbnails (`NATIVE_ONLY` in
  `thumbs/app.tsx`).
- **Files**: the fake `docs::shots::file` answers with `public/shots`, which the build fills with the pages of `shots/`
  and the pictures of the SDK's `examples/catalog7`.
- **Pages are Markdown first.** `src/lib/docs.ts` writes each page's Markdown (component pages from `catalog.json`,
  the guides from `src/lib/content.ts`, notes from `src/lib/notes.ts`); the HTML page draws that Markdown on the
  server (`Prose`, with the host's parser and highlighter), and `<slug>.md` serves it with each example's source
  inline and absolute links. A ```` ```example ```` block names a live example.

## The playground

`/playground` runs an agent with no server of ours in it. A visitor brings a key of Anthropic, OpenAI or DeepSeek, or
watches a run whose model side was written in advance.

- **The loop** (`src/playground/loop.ts`) is iii's harness turn loop in TypeScript, for one session: not the harness
  itself, which is a Rust worker on an engine. Its functions are `app::write`, `app::edit` and `docs::read`.
- **The lab** (`lab/`, built into `public/lab/lab.js` by `scripts/build-lab.mjs`) is a Web Worker with the TSX compiler
  and QuickJS in WebAssembly. It compiles what the model wrote, runs it once, and its errors go back to the model.
- **The key** is held by the provider's client in memory (`src/playground/providers/`), and goes from the browser to the
  provider. The page's Content-Security-Policy (`next.config.ts`) allows requests to those three hosts and to no other,
  this site included, so the page is entered and left by whole page loads (`SiteLink`). Never add a route, a proxy or a
  log that could see it. `test/playground.test.ts` checks where it goes.
- **The written runs** (`src/playground/runs.ts`) end on `examples/play-*.tsx`. Their drafts are made from those files, so
  after a change to one, run the tests.

## What is measured

The same as on iii.dev and its docs, with the same accounts: Google Tag Manager with GA4, Common Room and PostHog
(`src/lib/analytics.ts`). Only the build iii.dev serves has it (`MEASURED` in `src/lib/site.ts`): a local run or a
preview measures nothing.

- **Nothing loads before the visitor accepts.** The banner (`src/components/analytics.tsx`) and the choice
  (`iii_cookie_consent`) are iii.dev's: who chose there is not asked again here. PostHog comes from the site's own
  `/posthog-consent.js` (iii-hq/iii, `website/public`), which calls `window.iiiFlushPostHog` when it is ready.
- **The playground loads none of it**, because its page holds a visitor's key: its layout has no `<Analytics />`, and its
  Content-Security-Policy would refuse it. What happens there is noted in `localStorage`, if the visitor has accepted,
  and the next page of the site they open sends it. Who leaves from the playground and never returns is not counted.
- **The events** are the type `Events`. They say which provider and which idea, and never what somebody wrote, what a
  model answered, a key, a model's id or an error's text.
- Mark what moves by itself with `ph-no-capture`: PostHog's session replay would write down every frame of it.

| Event | When |
|---|---|
| `code_copied` | Code, a page's Markdown or an app of the playground is copied or saved. |
| `playground_asked` | The home page's box sends somebody to the playground. |
| `playground_key` | A key is tried, and whether it works. |
| `playground_run`, `playground_app`, `playground_change` | A run starts, its app first runs, something more is asked. |

## Routes (under `/components`)

| Route | What it is |
|---|---|
| `/` | Home: what there is to see, a section each. |
| `/dashboards`, `/dashboards/<id>` | The gallery of dashboards, and one at any window width with its source. |
| `/workers` | Our workers' own apps, with each call they make. |
| `/playground` | An agent that builds a screen in the browser. |
| `/start`, `/catalog` | What native-ui is and a quick start; every component, with a search. |
| `/<component>` | One per catalogue type (`/chart`, `/list-detail`…). |
| `/api`, `/examples`, `/icons`, `/protocol` | The `iii` API, whole-screen examples, the icon grid, the wire reference. |
| `/<slug>.md` | Every page as Markdown (`/index.md` for the home). |
| `/llms.txt`, `/llms-full.txt` | The index for agents, and every page in one file. |
| `/catalog.json` | The catalogue, as the SDK ships it. |
