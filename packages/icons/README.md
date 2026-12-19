# @iii-workers/icons

The one icon set every console UI in this repo uses: the ADE (`ade/web`), the
Traces package and every worker page (`<worker>/ui`). It follows the iOS app's rule
(`app/apple/IiiIde/UI/Icons/Iconly.swift`): every icon is **Iconly Bold** (filled),
the curved cut where Iconly has one and the regular one otherwise; only plus, X,
search, the arrows and the chevrons are thin stroke glyphs (1.5 on the 24 grid).
Icons the iOS app also draws use its exact path data (the manifest notes say so).
Where Iconly has no icon for an idea, we draw one in the same filled language.

## Using an icon

```tsx
import { Search, ChevronDown, type IconComponent } from '@iii-workers/icons'

<Search className="size-4 text-ink-faint" />
<ChevronDown aria-label="Expand" className="size-4" />
```

- **Size** comes from the className (`size-4` = 16px, the console's icon
  size). `size={16}` works too.
- **Colour** comes from the text colour (`text-ink-faint`, `text-warn`):
  shapes and lines paint in `currentColor`.
- Icons are decorative (`aria-hidden`) unless you pass `aria-label`.
- Names and props match lucide-react's (`size`, `color`, `strokeWidth` is
  accepted and ignored; the line weight is fixed at 1.5), so `LucideIcon` / `LucideProps` exist as aliases of
  `IconComponent` / `IconProps`. New code should use the `Icon*` names.
- Every rendered icon carries `class="iii-icon"` and
  `data-iii-icon="<file>"` (for example `data-iii-icon="chevron-down"`) for
  CSS and tests.

Add it to a UI with `"@iii-workers/icons": "workspace:*"` in that UI's
`package.json`. It is source-only: each UI bundles just the icons it imports.

## Where things live

| Path | What |
|---|---|
| `svg/<name>.svg` | The source of truth: one SVG per icon, as downloaded from Iconly or as drawn here. Teammates can drop these into Figma or any other tool. |
| `manifest/*.json` | Export name → file, plus where it came from (`iconly` with its Iconly id and name, or `custom`). One file per batch so parallel work never conflicts. |
| `src/generated.tsx` | Generated React components. Never edit by hand. |
| `src/icon.tsx` | The shared 24×24 frame and the `IconProps` type. |
| `scripts/build.mjs` | `svg/` + `manifest/` → `src/generated.tsx`. |

## Adding an icon

1. **Look in Iconly first**: style **Bold**, type **curved** (else **regular**). If the iOS app already has the icon, copy its path data from `Iconly.swift` instead. Download the
   SVG unchanged into `svg/<kebab-name>.svg`.
2. **Only if Iconly has nothing that reads as the same idea**, draw one: 24×24
   viewBox, solid filled shapes (`fill="#000000"`, which the build turns into
   `currentColor`), about 2px corner rounding, cut-outs with
   `fill-rule="evenodd"` or a `<mask>`, content inside roughly 2–22. Plus,
   X, search, arrows and chevrons are the exception: thin strokes
   (`stroke="#000000" stroke-width="1.5" stroke-linecap="round"
   stroke-linejoin="round" fill="none"`). Hold it beside two or three Iconly
   Bold icons at 16px and 24px before committing.
   Follow the `better-svg` skill.
3. Add an entry to a manifest file:
   ```json
   { "Rocket": { "file": "rocket", "source": "iconly", "iconlyId": 1234, "iconlyName": "Rocket" },
     "Dot": { "file": "dot", "source": "custom", "note": "Iconly has no bare dot" },
     "Pencil": { "alias": "PenLine" } }
   ```
4. Run `pnpm --filter @iii-workers/icons build`, and commit the SVG, the
   manifest and `src/generated.tsx` together. `node scripts/build.mjs --check`
   fails if the generated file is out of date.
