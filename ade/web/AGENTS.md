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

Worker stylesheets (`<worker>/ui/styles.css`) read the same tokens through
`var()`: `var(--color-ink)`, `var(--text-sm)`, `var(--radius-md)`. The public
list is `packages/console-ui/token-names.mjs`.

A shared part names itself for styles: `{...part('menu.item')}` from
`src/lib/parts.ts`, before the caller's props, with a name from
`packages/console-ui/part-names.mjs`. A trigger passes its `render` along, so a
button that opens a menu stays a `button`. Names are only added. Text and
buttons a person needs to decide or to stop something get
`data-iii-must-show`.
