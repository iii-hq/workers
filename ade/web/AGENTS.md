# ADE console: design system rules

After changing anything under `src/`, run `pnpm lint:design` and fix every
error. CI runs the same command (the `ade-web` job), so a red local run is a
red PR.

- **Colours** come from the shadcn preset `b1YmqwEoy` (nova, neutral, blue)
  variables in `src/index.css`, through tokens (`bg-card`, `text-ink-faint`,
  `border-border`, `bg-scrim`, …). No Tailwind palette (`neutral-*`, `zinc-*`,
  `white`, `black`), no hex, no `bg-[#…]`.
- **Sizes** are on the scale: `text-meta` 11 / `text-xs` 12 / `text-body` 13 /
  `text-sm` 14 / `text-base` 16, spacing in 0.25 steps (`p-1.75`, not
  `p-[7px]`), control heights `h-control-xs` 24 / `-sm` 28 / `-md` 32 /
  `-lg` 36 / `-touch` 44, corners from the preset's one `--radius` (0.625rem):
  `rounded-sm` 6 / `-md` 8 / `-lg` 10 / `-xl` 14 / `-2xl` 18.
  All of them are set once in `src/index.css`: change the token there, never
  the value at a call site. Theme variables use the shorthand `duration-(--motion-duration-control)`,
  never `duration-[var(--…)]`.
- **Buttons**: anything that looks like a button is `Button`
  (`src/components/shadcn/button.tsx`) with a `variant` (default, secondary,
  destructive, ghost, quiet, link) and a `size` (xs, sm, default, lg, touch,
  icon-xs … icon-touch); icon-only is `IconButton` (label + tooltip). A
  toggle is the same Button with `aria-pressed`. A clickable row, card, tab
  or chip is `Pressable` (an unstyled button with the shared focus ring).
  Never a raw `<button>`: `src/lib/control-conformance.test.ts` fails on one.
- **Components** come from `src/components/shadcn` and `src/components/ui`.
  Callers pass layout only (width, margin, flex). A new look is a variant or a
  component in `components/ui`, not a `className` on someone else's component.
  To give a Base UI trigger a design-system look, use `render`:
  `<PopoverTrigger render={<ToolbarPill />}>`.
- **No inline styles.** A dynamic value is a CSS variable:
  `style={{ '--thumb-x': '24px' }}` + `translate-x-(--thumb-x)`.

Code written before the gate is counted in `eslint-suppressions.json`. A file
can keep its count but never grow it. After fixing a legacy finding run
`pnpm lint:design:prune`; ESLint fails while a suppression is left over. Never
run `eslint --suppress-all` to turn a build green.

## React Compiler

The build runs the [React Compiler](https://react.dev/learn/react-compiler) over
`src/` and `packages/traces-ui/src`, so a component draws again only when
something it uses changed. New components need no `useMemo` or `useCallback` for
that.

**What a component shows has to come from its props, state or hooks.** The
clock, the address bar, `localStorage` and module variables change without the
component being told, so text read from them while drawing stands still:

- An age or a date is `<LiveText read={() => shortAge(at)} />` or `useLive`
  (`src/hooks/use-live-text.tsx`), which also follow the date format setting.
- The address is `useHash()`, module state is `useSyncExternalStore`.
- A hook is called by a name like `useValue`, also as a part of an object. The
  compiler takes `store.use()` for a plain function and runs it once.
- `'use no memo'` as a component's first line leaves it out. Say why beside it.
- A list that draws on every word of a reply keeps its rows with
  `memo(Row, knownEqual)` (`src/components/chat/kept-row.tsx`). That needs
  handlers known to be equal: `later`, `bound` or `made`, or a
  `useStableCallback` for one that reads what changes. Never call that one
  while drawing: it still answers for the draw before.

`pnpm lint:design` checks this for `src/` (`ade/no-hidden-read`), through the
helpers a component calls too. It is a net with holes: it doesn't see a mutated
`Map` or ref, a function kept in an object, a variable another module exports, or
a `now` that is handed on empty, and it doesn't look at `packages/traces-ui`. What was there before is counted in
`eslint-suppressions.json` and may only shrink.

It leaves out a component it cannot prove safe, without a word from the build.
The usual reasons are a ref read or written while drawing, `try` with `finally`,
`throw` inside `try`, and a dependency list that is not exact.
`src/lib/react-compiler-coverage.test.ts` prints each one with its place in the
code. `react-compiler-skips.json` counts those from before the compiler was on:
lower a count when you fix one, never raise it (CI compares it with the base).

Tests with `// @vitest-environment jsdom` run compiled code. Tests in the node
environment run the source as it is written.

Worker stylesheets (`<worker>/ui/styles.css`) read the same tokens through
`var()`: `var(--color-ink)`, `var(--text-sm)`, `var(--radius-md)`. The public
list is `packages/console-ui/token-names.mjs`.
