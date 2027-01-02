# The screens of the canvas worker

A native UI of catalogue 7 ([`packages/native-ui`](../../packages/native-ui/README.md)):
the library, an open canvas with its notes and rounds, a page that plays, and
four widgets for Home. `src/model` works out what is shown without a screen;
`src/pages` has a file for each page; `src/desk.ts` holds an open canvas, which
the phone and the computer draw each in its own way.

```sh
pnpm --dir canvas/native-ui typecheck
pnpm --dir canvas/native-ui test
pnpm --dir canvas/native-ui build   # dist/native.js, which the worker serves
```

`test/world.ts` is the worker in memory, with made-up canvases: the tests run on
it, and so can a page of the web preview.

No test depends on how busy the machine is. Timers and dates go by the clock
that `host.tick` moves, and the 250 ms a step may take, by the work the script
does in it (`test/clock.ts`).

## Known

- **The size of the person's letters isn't told to a native UI** (`iii.env` has
  no such key). The name of a section is hidden while the screens over it are
  too near for it (`nameZoom` in `src/model/look.ts`), and that is worked out
  for letters of the usual size. With much larger ones a name can touch the
  screen above it, close to the zoom from which it is drawn.
