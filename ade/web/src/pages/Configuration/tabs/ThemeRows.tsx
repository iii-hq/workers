import {
  type CSSProperties,
  type KeyboardEvent,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { AgentLook } from '@/components/AgentLookNotice'
import { Pressable } from '@/components/ui/Pressable'
import { useMediaQuery } from '@/hooks/use-media-query'
import { showTheme, useTheme } from '@/hooks/use-theme'
import {
  drawnContrast,
  MORE_CONTRAST_QUERY,
  useAppearance,
} from '@/lib/appearance-prefs'
import {
  chooseOffered,
  choose as chooseTheme,
  onScreen,
} from '@/lib/theme/chosen'
import { useColors } from '@/lib/theme/colors'
import type { Draft } from '@/lib/theme/draft'
import { guardPalette } from '@/lib/theme/guard'
import {
  type AddedTheme,
  isBuiltIn,
  type NotKept,
  themesFor,
  useAddedThemes,
} from '@/lib/theme/library'
import { type Mode, OWN_LOOK_COLORS } from '@/lib/theme/palette'
import { OWN_LOOK, type Theme } from '@/lib/theme/themes'
import { WHY } from '@/lib/theme/why'
import { cn } from '@/lib/utils'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'
import { AddedThemesRow } from './AddedThemesRow'

const OWN: Record<Mode, AddedTheme> = {
  light: { id: OWN_LOOK, name: 'iii' },
  dark: { id: OWN_LOOK, name: 'iii' },
}

/** A small console in the theme's colours: sidebar, a few words, a button. */
function Preview({ theme, mode }: { theme: Theme; mode: Mode }) {
  const [prefs] = useAppearance()
  const drawn = drawnContrast(prefs, useMediaQuery(MORE_CONTRAST_QUERY))
  const colors = useMemo(
    () =>
      theme.id === OWN_LOOK
        ? OWN_LOOK_COLORS[mode]
        : guardPalette(mode, theme[mode]?.colors ?? {}, drawn).palette,
    [theme, mode, drawn],
  )
  return (
    <span
      aria-hidden
      className="flex h-16 w-full overflow-hidden rounded-md bg-(--preview-page)"
      style={
        {
          '--preview-page': colors.background,
          '--preview-side': colors.sidebar,
          '--preview-words': colors.foreground,
          '--preview-quiet': colors['muted-foreground'],
          '--preview-button': colors.primary,
        } as CSSProperties
      }
    >
      <span className="flex w-1/4 flex-col gap-1.5 bg-(--preview-side) p-1.5">
        <span className="h-1 rounded-full bg-(--preview-words) opacity-60" />
        <span className="h-1 w-2/3 rounded-full bg-(--preview-words) opacity-40" />
      </span>
      <span className="flex flex-1 flex-col gap-1.5 p-2">
        <span className="h-1 w-3/4 rounded-full bg-(--preview-words)" />
        <span className="h-1 w-1/2 rounded-full bg-(--preview-quiet)" />
        <span className="mt-auto h-3 w-8 self-end rounded-sm bg-(--preview-button)" />
      </span>
    </span>
  )
}

/**
 * The themes that have colours for one mode, as a radio group: the arrow keys
 * move the choice, and it shows at once if the page is in that mode. So does a
 * theme the mouse points at, until it leaves; `still` while one is being made.
 */
function ThemeChoice({
  mode,
  label,
  still,
}: {
  mode: Mode
  label: string
  still: boolean
}) {
  const [prefs] = useAppearance()
  const [pageMode] = useTheme()
  const [failed, setFailed] = useState<NotKept | null>(null)
  const clicks = useRef(0)
  const points = !still && pageMode === mode
  // Settings can close under the pointer.
  useEffect(() => {
    if (points) return () => showTheme(null)
  }, [points])
  useColors()
  const added = themesFor(mode, useAddedThemes())
  const themes = [OWN[mode], ...added]
  const chosen = onScreen(mode, prefs)
  const found = themes.findIndex((theme) => theme.id === chosen.id)
  // A theme that is gone shows as iii's own look, which is what is painted. An
  // agent's look is painted all the same: then none of these is chosen.
  const at = found < 0 && !chosen.byAgent ? 0 : found
  const choose = async (theme: AddedTheme) => {
    const ids = { [mode]: theme.id }
    clicks.current += 1
    const mine = clicks.current
    if (theme.offered) {
      const why = await chooseOffered(theme, ids)
      // The answer to an earlier click says nothing about the last one.
      if (mine !== clicks.current) return
      setFailed(why)
      if (why) return
    } else {
      setFailed(null)
      chooseTheme(ids)
    }
    // Chosen is chosen, wherever the mouse is.
    showTheme(null)
  }

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const forward = event.key === 'ArrowRight' || event.key === 'ArrowDown'
    const back = event.key === 'ArrowLeft' || event.key === 'ArrowUp'
    // Alt and an arrow is the browser's way back.
    if (event.altKey || event.ctrlKey || event.metaKey) return
    if (!forward && !back) return
    event.preventDefault()
    const cards = [
      ...event.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]'),
    ]
    // From the card with the focus: an agent's that couldn't be chosen has it
    // all the same.
    const from = Math.max(
      0,
      cards.findIndex((card) => card === event.target),
    )
    const next = (from + (forward ? 1 : -1) + themes.length) % themes.length
    void choose(themes[next])
    cards[next]?.focus()
  }

  return (
    <div
      role="radiogroup"
      aria-label={label}
      onKeyDown={onKeyDown}
      onPointerLeave={points ? () => showTheme(null) : undefined}
      className="grid w-full grid-cols-[repeat(auto-fill,minmax(7.5rem,1fr))] gap-3"
    >
      {themes.map((theme, index) => (
        <Pressable
          key={theme.id}
          role="radio"
          aria-checked={index === at}
          tabIndex={index === Math.max(0, at) ? 0 : -1}
          onClick={() => void choose(theme)}
          onPointerEnter={(event) => {
            if (points && event.pointerType === 'mouse') {
              showTheme({ theme, mode })
            }
          }}
          className={cn(
            'flex min-w-0 flex-col gap-2 rounded-xl border p-1.5 text-left text-sm hover:bg-surface-hover',
            index === at
              ? 'border-ink bg-surface-selected text-ink'
              : 'border-border text-ink-faint',
          )}
        >
          <Preview theme={theme} mode={mode} />
          <span className="flex min-w-0 flex-wrap items-baseline gap-x-1.5 px-1 pb-0.5">
            <span className="max-w-full truncate">
              <bdi>{theme.name}</bdi>
            </span>
            {/* A name can look like one of iii's; this can't. */}
            {isBuiltIn(theme.id) ? null : (
              <span className="shrink-0 text-xs text-ink-ghost">
                {theme.from
                  ? `from ${theme.from.split('/')[0]}${theme.away ? ', away' : ''}`
                  : theme.by_agent
                    ? 'by an agent'
                    : 'yours'}
              </span>
            )}
          </span>
        </Pressable>
      ))}
      {failed ? (
        <p role="alert" className="col-span-full text-sm text-alert">
          It wasn’t chosen. {WHY[failed]}
        </p>
      ) : null}
    </div>
  )
}

/** One theme for light and one for dark; `system` switches between them. */
export function ThemeRows() {
  const [draft, setDraft] = useState<Draft | null>(null)
  const still = draft !== null
  const [{ agentLook }] = useAppearance()
  return (
    <>
      {agentLook ? (
        <li className="flex py-4 text-ink">
          <AgentLook className="flex-1" />
        </li>
      ) : null}
      <SettingsRow
        id={GENERAL_ANCHOR.lightTheme}
        label="Light theme"
        description="The colours while iii is light."
        layout="stacked"
        control={<ThemeChoice mode="light" label="Light theme" still={still} />}
      />
      <SettingsRow
        id={GENERAL_ANCHOR.darkTheme}
        label="Dark theme"
        description="The colours while iii is dark."
        layout="stacked"
        control={<ThemeChoice mode="dark" label="Dark theme" still={still} />}
      />
      <AddedThemesRow draft={draft} onDraft={setDraft} />
    </>
  )
}
