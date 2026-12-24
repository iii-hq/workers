# @iii-dev/native-ui-docs

The native-ui documentation site, served at `iii.dev/components` (Next.js, `basePath: '/components'`). A page per
catalogue component with live examples, its props, events and slots; the icons; the protocol and catalogue reference;
the `iii` API; and a Markdown version of every page for agents.

Private to this repository (not published).

## Run

```sh
pnpm --filter @iii-dev/native-ui-docs build   # builds every example with buildNativeUi, then next build
pnpm --filter @iii-dev/native-ui-docs start   # http://127.0.0.1:4920/components (PORT and HOST override)
pnpm --filter @iii-dev/native-ui-docs dev     # the same address, with hot reload
pnpm --filter @iii-dev/native-ui-docs typecheck
pnpm --filter @iii-dev/native-ui-docs test
```

## How it is made

- **Examples** are native-ui apps in `examples/<id>.tsx` (namespace `docs`), listed in `examples/manifest.ts` with
  the component or topic they illustrate. `scripts/build-examples.mjs` bundles each with the SDK's `buildNativeUi`
  (smoke run included) into `public/bundles/<id>.js`, and writes `src/generated/examples.json` (each one's source,
  catalogue and hash). Their engine calls and observed functions are fakes in `src/lib/fixtures.ts`.
- **Previews** run those bundles with `@iii-dev/native-ui-web` in a Web Worker, compact (phone width) or wide, in the
  page's theme. They start as they near the screen.
- **What the web host doesn't draw** (`WEB_MISSING` in `src/lib/catalog.ts`: most of what catalogue 5 added, and
  Video): the examples of catalogues 5 and 6 show their source and a line saying the iii app draws them, with no live
  preview (HtmlView's has one, and those `DRAWN` in `src/lib/examples.ts` names), and those types' cards on the overview are static thumbnails (`NATIVE_ONLY` in
  `thumbs/app.tsx`).
- **Files**: the fake `docs::shots::file` answers with `public/shots`, which the build fills with the pages of `shots/`
  and the pictures of the SDK's `examples/catalog7`.
- **Pages are Markdown first.** `src/lib/docs.ts` writes each page's Markdown (component pages from `catalog.json`,
  the guides from `src/lib/content.ts`, notes from `src/lib/notes.ts`); the HTML page draws that Markdown on the
  server (`Prose`, with the host's parser and highlighter), and `<slug>.md` serves it with each example's source
  inline and absolute links. A ```` ```example ```` block names a live example.

## Routes (under `/components`)

| Route | What it is |
|---|---|
| `/` | Overview: what native-ui is, a quick start, `defineApp`, the catalogue versions, every component. |
| `/<component>` | One per catalogue type (`/chart`, `/list-detail`…). |
| `/api`, `/examples`, `/icons`, `/protocol` | The `iii` API, whole-screen examples, the icon grid, the wire reference. |
| `/<slug>.md` | Every page as Markdown (`/index.md` for the overview). |
| `/llms.txt`, `/llms-full.txt` | The index for agents, and every page in one file. |
| `/catalog.json` | The catalogue, as the SDK ships it. |
