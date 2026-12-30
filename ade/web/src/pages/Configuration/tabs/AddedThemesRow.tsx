import { Download, Pencil, Trash2 } from '@iii-workers/icons'
import { type ChangeEvent, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { Button } from '@/components/shadcn/button'
import { useConfirm } from '@/components/ui/ConfirmDialog'
import { IconButton } from '@/components/ui/IconButton'
import { showTheme, useTheme } from '@/hooks/use-theme'
import { readAppearance } from '@/lib/appearance-prefs'
import { onScreen, undoAgentLook } from '@/lib/theme/chosen'
import { type Draft, editDraft, newDraft } from '@/lib/theme/draft'
import { guardPalette } from '@/lib/theme/guard'
import { deleteTheme, saveTheme } from '@/lib/theme/installation'
import {
  asCopy,
  freeId,
  isBuiltIn,
  themeNamed,
  useAddedThemes,
  useAreInstalled,
} from '@/lib/theme/library'
import type { Mode } from '@/lib/theme/palette'
import {
  MAX_THEME_BYTES,
  type ReadTheme,
  readThemeFile,
  ThemeFileError,
  writeThemeFile,
} from '@/lib/theme/theme-file'
import { themeName } from '@/lib/theme/theme-name'
import type { Theme } from '@/lib/theme/themes'
import { WHY } from '@/lib/theme/why'
import { cn } from '@/lib/utils'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'
import { ThemeEditor } from './ThemeEditor'

/** More files at once are a mistake, such as a whole folder. */
const MOST_FILES = 20

/** What became of one file: a sentence, or a question still open. */
type Said = {
  text: string
  failed?: boolean
  /** Another theme has this name: it waits for the person's word. */
  waiting?: ReadTheme
}
type Outcome = Said & { key: number }

const other = (mode: Mode): Mode => (mode === 'dark' ? 'light' : 'dark')

const count = (number: number, one: string) =>
  `${number} ${one}${number === 1 ? '' : 's'}`

async function add({ theme, left }: ReadTheme): Promise<Said> {
  const failed = await saveTheme(theme)
  if (failed) {
    return {
      text: `“${theme.name}” wasn’t added. ${WHY[failed]}`,
      failed: true,
    }
  }
  const changed = (['light', 'dark'] as const).reduce(
    (sum, mode) =>
      sum +
      (theme[mode]
        ? guardPalette(mode, theme[mode].colors).adjusted.length
        : 0),
    0,
  )
  return {
    text: [
      `“${theme.name}” is added.`,
      changed > 0 &&
        `${count(changed, 'colour')} changed so that everything can be read and told apart.`,
      left.length > 0 && `Left out: ${left.join(', ')}.`,
    ]
      .filter(Boolean)
      .join(' '),
  }
}

async function read(file: File): Promise<Said> {
  try {
    if (file.size > MAX_THEME_BYTES) {
      throw new ThemeFileError('This file is too big for a theme.')
    }
    const found = readThemeFile(await file.text(), file.name)
    const { name, id } = found.theme
    const there = themeNamed(name)
    // Nobody else's theme goes by the name of one of iii's.
    if (isBuiltIn(there?.id ?? id)) {
      return await add({ ...found, theme: asCopy(found.theme) })
    }
    if (!there) {
      return await add({
        ...found,
        theme: { ...found.theme, id: freeId(name) },
      })
    }
    return {
      text: `You already have a theme called “${there.name}”.`,
      waiting: found,
    }
  } catch (error) {
    const why =
      error instanceof ThemeFileError
        ? error.message
        : 'This file could not be read.'
    // A file's name is somebody else's text, too.
    const name = themeName(file.name, 'This file')
    return { text: `${name}: ${why} Nothing was changed.`, failed: true }
  }
}

function exportTheme(theme: Theme): void {
  const url = URL.createObjectURL(
    new Blob([writeThemeFile(theme)], { type: 'application/json' }),
  )
  const link = document.createElement('a')
  link.href = url
  link.download = `${theme.id}.json`
  document.body.append(link)
  link.click()
  link.remove()
  // On the next turn, so that Safari has the time to follow the click.
  window.setTimeout(() => URL.revokeObjectURL(url), 0)
}

/** The themes somebody made or added from a file. */
export function AddedThemesRow({
  draft,
  onDraft,
}: {
  /** The theme being made or changed; the page shows it meanwhile. */
  draft: Draft | null
  onDraft: (draft: Draft | null) => void
}) {
  const themes = useAddedThemes()
  const installed = useAreInstalled()
  const [mode] = useTheme()
  const [outcomes, setOutcomes] = useState<Outcome[]>([])
  const input = useRef<HTMLInputElement>(null)
  const make = useRef<HTMLButtonElement>(null)
  const lastKey = useRef(0)
  const { confirm, dialog } = useConfirm()

  /** New sentences take the place of old ones; an open question stays. */
  const say = (said: Said[]) => {
    const fresh = said.map((one) => {
      lastKey.current += 1
      return { ...one, key: lastKey.current }
    })
    setOutcomes((all) => [...all.filter((one) => one.waiting), ...fresh])
  }
  /** What had the focus is gone: it goes on where the next step is. */
  const focusOn = () => requestAnimationFrame(() => make.current?.focus())

  const open = (next: Draft) => {
    const side = next.theme[mode] || !next.from ? mode : other(mode)
    // Before the editor is there, so that it starts in the right mode.
    showTheme({ theme: next.theme, mode: side })
    onDraft(next)
  }

  const choose = async (event: ChangeEvent<HTMLInputElement>) => {
    const files = [...(event.target.files ?? [])]
    // The same file can be chosen again right after.
    event.target.value = ''
    if (files.length > MOST_FILES) {
      say([
        {
          text: `Choose at most ${MOST_FILES} files at once. Nothing was changed.`,
          failed: true,
        },
      ])
      return
    }
    const said: Said[] = []
    // One after the other: two files may bring the same name.
    for (const file of files) said.push(await read(file))
    say(said)
  }

  const answer = async (outcome: Outcome, both: boolean) => {
    const found = outcome.waiting
    if (!found) return
    // By its name as it is now: the one that had it may have another, or be
    // gone.
    const { name } = found.theme
    const theme = both
      ? asCopy(found.theme)
      : { ...found.theme, id: themeNamed(name)?.id ?? freeId(name) }
    const said = await add({ ...found, theme })
    setOutcomes((all) =>
      all.map((one) =>
        one.key === outcome.key ? { ...said, key: one.key } : one,
      ),
    )
    focusOn()
  }

  const remove = async (theme: Theme) => {
    const sure = await confirm({
      title: `Delete “${theme.name}”?`,
      description: 'Export it first if you want to keep it.',
      confirmLabel: 'Delete',
      tone: 'danger',
      // After a yes the row is gone; the focus goes where we send it.
      returnFocus: 'cancel',
    })
    if (!sure) return
    const failed = await deleteTheme(theme.id)
    if (failed) {
      const text = `“${theme.name}” wasn’t deleted. ${WHY[failed]}`
      say([{ text, failed: true }])
      return
    }
    if (readAppearance().agentLook?.id === theme.id) undoAgentLook()
    say([{ text: `“${theme.name}” is deleted.` }])
    focusOn()
  }

  return (
    <SettingsRow
      id={GENERAL_ANCHOR.addedThemes}
      label="Your themes"
      description={`Make one, or add a theme file from iii, VS Code or T3 Code. Only its colours are used. ${
        installed
          ? 'Every browser that uses this server has them; which one is used is up to each.'
          : 'They are kept in this browser.'
      }`}
      layout="stacked"
      control={
        <div className="flex w-full flex-col items-start gap-3">
          {themes.length > 0 ? (
            <ul className="flex w-full flex-col gap-0.5">
              {themes.map((theme) => (
                <li key={theme.id} className="flex min-h-11 items-center gap-1">
                  <span className="min-w-0 truncate text-sm font-medium text-ink">
                    <bdi>{theme.name}</bdi>
                  </span>
                  <span className="min-w-0 flex-1 truncate px-2 text-xs text-ink-faint">
                    {theme.light && theme.dark
                      ? 'Light and dark'
                      : theme.light
                        ? 'Light only'
                        : 'Dark only'}
                    {theme.by_agent ? ', by an agent' : null}
                  </span>
                  <IconButton
                    label={`Edit ${theme.name}`}
                    disabled={draft !== null}
                    onClick={() => open(editDraft(theme))}
                  >
                    <Pencil aria-hidden />
                  </IconButton>
                  <IconButton
                    label={`Export ${theme.name}`}
                    onClick={() => exportTheme(theme)}
                  >
                    <Download aria-hidden />
                  </IconButton>
                  <IconButton
                    label={`Delete ${theme.name}`}
                    disabled={draft !== null}
                    onClick={() => void remove(theme)}
                  >
                    <Trash2 aria-hidden />
                  </IconButton>
                </li>
              ))}
            </ul>
          ) : null}
          {draft ? (
            <ThemeEditor
              key={draft.theme.id}
              start={draft}
              onClose={(saved) => {
                // Drawn at once, so that the button is there to take the focus.
                flushSync(() => onDraft(null))
                make.current?.focus()
                if (saved) say([{ text: `“${saved}” is saved.` }])
              }}
            />
          ) : (
            <div className="flex flex-wrap gap-2">
              <Button
                ref={make}
                type="button"
                variant="outline"
                onClick={() => {
                  open(newDraft(onScreen(mode, readAppearance()).theme, mode))
                }}
              >
                Make a theme
              </Button>
              <Button
                type="button"
                variant="outline"
                onClick={() => input.current?.click()}
              >
                Add from a file
              </Button>
            </div>
          )}
          <input
            ref={input}
            type="file"
            accept=".json,.jsonc,application/json"
            multiple
            hidden
            aria-label="Theme files"
            onChange={(event) => void choose(event)}
          />
          {/* Always there: a screen reader only hears a place it knows. */}
          <div aria-live="polite" className="w-full">
            <ul className="flex flex-col gap-2">
              {outcomes.map((outcome) => (
                <li
                  key={outcome.key}
                  className={cn(
                    'text-sm [overflow-wrap:anywhere]',
                    outcome.failed ? 'text-alert' : 'text-ink-faint',
                  )}
                >
                  {outcome.text}
                  <Question
                    outcome={outcome}
                    disabled={draft !== null}
                    onAnswer={(one, both) => void answer(one, both)}
                  />
                </li>
              ))}
            </ul>
          </div>
          {dialog}
        </div>
      }
    />
  )
}

function Question({
  outcome,
  disabled,
  onAnswer,
}: {
  outcome: Outcome
  /** While a theme is being made, or saving it would undo the answer. */
  disabled: boolean
  onAnswer: (outcome: Outcome, both: boolean) => void
}) {
  const found = outcome.waiting
  if (!found) return null
  const { name } = found.theme
  return (
    <span className="mt-2 flex gap-2">
      <Button
        type="button"
        variant="outline"
        aria-label={`Replace ${name}`}
        disabled={disabled}
        onClick={() => onAnswer(outcome, false)}
      >
        Replace
      </Button>
      <Button
        type="button"
        variant="outline"
        aria-label={`Keep both ${name}`}
        disabled={disabled}
        onClick={() => onAnswer(outcome, true)}
      >
        Keep both
      </Button>
    </span>
  )
}
