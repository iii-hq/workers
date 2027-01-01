# Theme files: `iii-theme`, version 1

Settings, Appearance, Your themes writes this file when you export a theme, and
reads it when you add one. It is JSON; comments and a last comma are allowed.
[`iii-theme.example.json`](iii-theme.example.json) is a complete one.

| Field | | |
|---|---|---|
| `format` | required | `"iii-theme"` |
| `version` | required | `1`. A file with another version is refused. |
| `name` | optional | Up to 48 signs on one line. Without it, the file's name is used. |
| `light`, `dark` | one at least | The colours while the console is light, or dark. A theme can be chosen for the modes it has. |

A mode has two fields:

- `colors`: names from the list below, one at least. Give `background` and
  `primary`; whatever is missing is worked out from them.
- `code`, optional: `keyword`, `function`, `constant`, `string`, `type`,
  `attribute`. What is missing is iii's own.

## Colours

`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `hsl()` or `oklch()`, each
with an alpha if you like. Named colours, `var()` and anything else CSS knows
are not read.

Angles are in degrees, with or without `deg`; `turn`, `rad` and `none`
are not read. `null` and an empty text mean that
a colour isn't given.

## What the console may change

Whatever a file says, text has to be readable on every surface, and the meaning
of a colour has to stay. So the console may show other colours than the file's:

- The page and other surfaces have a lightness limit: a dark theme can't have a
  white page.
- Text moves lighter or darker until it reads. Text on a button may become black
  or white.
- A button's colour may get lighter, darker or paler, so that it stands out and
  isn't taken for a failure or a warning. Focus rings and marks may move too, and
  fields may get fainter.
- Failed, warning and fine stay red, amber and green, in shades that can be told
  apart.
- `destructive-ink` is always worked out from `destructive`.

An export holds the theme's own colours, not the ones shown instead.

## Names

| For | Names |
|---|---|
| The page and its text | `background`, `foreground`, `muted-foreground`, `ink-ghost` |
| Cards and menus | `card`, `card-foreground`, `popover`, `popover-foreground` |
| Buttons | `primary`, `primary-foreground`, `secondary`, `secondary-foreground` |
| Quiet areas and rows under the pointer | `muted`, `accent`, `accent-foreground` |
| Links and marks | `accent-ink`, `skill` |
| Lines, fields and the focus ring | `border`, `input`, `ring` |
| Failed, warning and fine | `destructive`, `destructive-foreground`, `destructive-ink`, `warning`, `success` |
| The sidebar | `sidebar`, `sidebar-foreground`, `sidebar-primary`, `sidebar-primary-foreground`, `sidebar-accent`, `sidebar-accent-foreground`, `sidebar-border`, `sidebar-ring` |
| Charts | `chart-1`, `chart-2`, `chart-3`, `chart-4`, `chart-5` |

## What isn't read

Everything else in the file is left out: other fields, CSS, addresses. As long
as one mode has a colour that can be read, the theme is added, and the settings
say how many colours couldn't be read and how many names iii doesn't know. Code
colours for a mode without `colors` are left out, too.

A file that isn't JSON, has another version, has no colour that can be read or is
larger than 1 MB is refused, and nothing changes.
