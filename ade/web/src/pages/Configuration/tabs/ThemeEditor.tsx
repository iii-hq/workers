import { RotateCcw } from '@iii-workers/icons'
import { useEffect, useId, useMemo, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Input } from '@/components/shadcn/input'
import { IconButton } from '@/components/ui/IconButton'
import { showTheme, useTheme } from '@/hooks/use-theme'
import {
  appearanceIsKept,
  readAppearance,
  writeAppearance,
} from '@/lib/appearance-prefs'
import { choose, onScreen } from '@/lib/theme/chosen'
import { flatten, parseColor, toHex } from '@/lib/theme/color'
import {
  type Draft,
  finished,
  undone,
  withColor,
  withName,
  withSide,
} from '@/lib/theme/draft'
import { guardPalette } from '@/lib/theme/guard'
import { deleteTheme, saveTheme } from '@/lib/theme/installation'
import { findTheme } from '@/lib/theme/library'
import type { Mode, Role } from '@/lib/theme/palette'
import { WHY } from '@/lib/theme/why'

/** A colour in words. Some words stand for several of the palette's roles, the
 *  first is the one that is shown. */
type Words = [roles: readonly [Role, ...Role[]], label: string]

const SEEDS: Words[] = [
  [['background'], 'Page'],
  [['primary', 'sidebar-primary'], 'Buttons'],
]

/** The others. What isn't set is worked out from the two. */
const MORE: Words[] = [
  [
    [
      'foreground',
      'card-foreground',
      'popover-foreground',
      'secondary-foreground',
      'accent-foreground',
    ],
    'Text',
  ],
  [['muted-foreground'], 'Quiet text'],
  [['ink-ghost'], 'Faintest text'],
  [['primary-foreground', 'sidebar-primary-foreground'], 'Text on buttons'],
  [['accent-ink'], 'Links and marks'],
  [['card'], 'Cards'],
  [['popover'], 'Menus and dialogs'],
  [['sidebar'], 'Sidebar'],
  [['sidebar-foreground', 'sidebar-accent-foreground'], 'Text in the sidebar'],
  [['muted'], 'Grey areas'],
  [['secondary'], 'Quiet buttons'],
  [['accent'], 'Row under the pointer'],
  [['sidebar-accent'], 'Sidebar row under the pointer'],
  [['border', 'sidebar-border'], 'Lines'],
  [['input'], 'Fields'],
  [['ring', 'sidebar-ring'], 'Focus ring'],
  [['destructive'], 'Failed'],
  [['warning'], 'Warning'],
  [['success'], 'Fine'],
  [['skill'], 'Skills'],
  [['chart-1'], 'Chart 1'],
  [['chart-2'], 'Chart 2'],
  [['chart-3'], 'Chart 3'],
  [['chart-4'], 'Chart 4'],
  [['chart-5'], 'Chart 5'],
]

/** As it looks on the page: the browser's picker knows no see-through. */
function hexOn(page: string, value: string): string {
  const [ground, color] = [parseColor(page), parseColor(value)]
  return color && ground ? toHex(flatten(color, ground)) : '#000000'
}

/** Save the draft, and choose it: it is what the page shows already. Gives
 *  back what is wrong, and has changed nothing then. */
async function save(
  draft: Draft,
  mode: Mode,
): Promise<{ name: string } | { wrong: string }> {
  const done = finished(draft)
  if ('wrong' in done) {
    return {
      wrong:
        done.wrong === 'no name'
          ? 'Give the theme a name.'
          : `There is a theme called “${done.by}” already. Choose another name.`,
    }
  }
  const { theme } = done
  const { from } = draft
  const before = from ? findTheme(from) : undefined
  const failed = await saveTheme(theme)
  if (failed) return { wrong: `The theme wasn’t saved. ${WHY[failed]}` }
  const prefs = readAppearance()
  const { lightTheme, darkTheme, agentLook } = prefs
  const chosen = (one: Mode) =>
    theme[one] && (one === mode || onScreen(one, prefs).id === from)
      ? theme.id
      : undefined
  choose({ light: chosen('light'), dark: chosen('dark') })
  if (!appearanceIsKept()) {
    // Saved but not chosen for the next opening is neither: all back.
    if (before) await saveTheme(before)
    else await deleteTheme(theme.id)
    writeAppearance({ lightTheme, darkTheme, agentLook })
    return { wrong: `The theme wasn’t saved. ${WHY['no room']}` }
  }
  return { name: theme.name }
}

/**
 * Make or change a theme. The page itself is the preview, in the mode it is
 * in; whoever opens the editor shows the draft first. Leaving without saving
 * puts back what was chosen.
 */
export function ThemeEditor({
  start,
  onClose,
}: {
  start: Draft
  /** `saved` is the name it was saved under. */
  onClose: (saved?: string) => void
}) {
  const [draft, setDraft] = useState(start)
  // The page's own: the switch in the header moves the editor along.
  const [mode] = useTheme()
  const [all, setAll] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const nameId = useId()
  const name = useRef<HTMLInputElement>(null)
  const editor = useRef<HTMLElement>(null)
  /** The pressed button is gone: on to the colour it was about. */
  const focusOn = (label: string) =>
    requestAnimationFrame(() =>
      editor.current
        ?.querySelector<HTMLElement>(`input[aria-label="${label}"]`)
        ?.focus(),
    )
  const { theme } = draft
  const side = theme[mode]

  useEffect(() => showTheme({ theme, mode }), [theme, mode])
  useEffect(() => () => showTheme(null), [])
  useEffect(() => name.current?.focus(), [])

  const { palette, adjusted } = useMemo(
    () => guardPalette(mode, side?.colors ?? {}),
    [mode, side],
  )
  const change = (next: (now: number) => Draft) => {
    // What is on its way to the server is what was seen.
    if (saving) return
    setProblem(null)
    setDraft(next(performance.now()))
  }

  const row = ([roles, label]: Words) => {
    const [role] = roles
    return (
      <li key={role} className="flex min-h-11 items-center gap-3">
        <Input
          type="color"
          aria-label={label}
          value={hexOn(
            side?.colors.background ?? palette.background,
            side?.colors[role] ?? palette[role],
          )}
          onChange={(event) => {
            const { value } = event.target
            change((now) => withColor(draft, mode, roles, value, now))
          }}
          className="w-12 shrink-0 cursor-pointer p-1"
        />
        <span className="min-w-0 flex-1">
          <span className="block truncate text-sm text-ink">{label}</span>
          {adjusted.includes(role) ? (
            <span className="block text-xs text-ink-faint">
              Shown a little different, so that it can be read or told apart
            </span>
          ) : null}
        </span>
        {side?.colors[role] !== undefined && role !== 'background' ? (
          <IconButton
            label={`Work out ${label.toLowerCase()} again`}
            onClick={() => {
              change((now) => withColor(draft, mode, roles, null, now))
              focusOn(label)
            }}
          >
            <RotateCcw aria-hidden />
          </IconButton>
        ) : null}
      </li>
    )
  }

  return (
    <section
      ref={editor}
      aria-label="Theme editor"
      className="flex w-full flex-col gap-4 rounded-xl border border-border bg-card p-4"
    >
      <div className="flex flex-wrap items-end gap-3">
        <label htmlFor={nameId} className="min-w-40 flex-1 text-sm text-ink">
          Name
          <Input
            id={nameId}
            ref={name}
            className="mt-1.5"
            value={theme.name}
            maxLength={48}
            onChange={(event) => {
              const { value } = event.target
              change((now) => withName(draft, value, now))
            }}
          />
        </label>
        <fieldset className="flex gap-2">
          <legend className="sr-only">Mode</legend>
          {(['light', 'dark'] as const).map((one) => (
            <Button
              key={one}
              type="button"
              variant="outline"
              aria-pressed={mode === one}
              className="aria-pressed:bg-surface-selected"
              onClick={() => showTheme({ theme, mode: one })}
            >
              {one === 'light' ? 'Light' : 'Dark'}
            </Button>
          ))}
        </fieldset>
      </div>

      {side ? (
        <>
          <ul className="grid gap-x-6 @[36rem]:grid-cols-2">
            {SEEDS.map(row)}
          </ul>
          <Button
            type="button"
            variant="ghost"
            className="self-start"
            aria-expanded={all}
            onClick={() => setAll(!all)}
          >
            {all ? 'Fewer colours' : 'All colours'}
          </Button>
          {all ? (
            <ul className="grid gap-x-6 @[36rem]:grid-cols-2">
              {MORE.map(row)}
            </ul>
          ) : null}
        </>
      ) : (
        <div className="flex flex-wrap items-center gap-3 text-sm text-ink-faint">
          This theme has no colours for {mode}. iii’s own are used there.
          <Button
            type="button"
            variant="outline"
            onClick={() => {
              change((now) => withSide(draft, mode, now))
              focusOn('Page')
            }}
          >
            Add {mode} colours
          </Button>
        </div>
      )}

      {problem ? (
        <p role="alert" className="text-sm text-alert">
          {problem}
        </p>
      ) : null}

      <div className="flex flex-wrap gap-2">
        <Button
          type="button"
          aria-busy={saving}
          onClick={async () => {
            if (saving) return
            setSaving(true)
            const done = await save(draft, mode)
            setSaving(false)
            if ('wrong' in done) setProblem(done.wrong)
            else onClose(done.name)
          }}
        >
          Save theme
        </Button>
        <Button
          type="button"
          variant="outline"
          disabled={saving || draft.past.length === 0}
          onClick={() => {
            setProblem(null)
            setDraft(undone(draft))
          }}
        >
          Undo
        </Button>
        <Button
          type="button"
          variant="ghost"
          disabled={saving}
          onClick={() => onClose()}
        >
          Cancel
        </Button>
      </div>
    </section>
  )
}
