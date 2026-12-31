import { useSyncExternalStore } from 'react'
import { partEntries, readPartChoice } from '../part-entries'
import { createPartKind, type PartOffer } from '../parts/part-kind'
import type { Mode } from './palette'
import {
  BUILT_IN_THEMES,
  isThemeId,
  OWN_LOOK,
  type Theme,
} from './themes'

/**
 * Which theme the person chose, one for light and one for dark. Each is a part
 * with looks to choose from, as the chat list is: the choice follows the
 * person through the engine (`part-kind.ts`), and a worker offers its colours
 * through the same call as everything else.
 *
 * A theme is known by its id, and a choice by its key: `ade:grove` is one of
 * iii's, `saved:my-theme` one that a person or an agent made, and what a worker
 * offers is `WORKER/ID` in both.
 */
export interface OfferedColors extends PartOffer {
  theme: WorkerTheme
}

/** A theme a worker offers. */
export interface WorkerTheme extends Theme {
  /** The worker's script it came from. */
  from?: string
}

const OWN = 'ade:'
const SAVED = 'saved:'
const isOwn = (id: string) =>
  id === OWN_LOOK || BUILT_IN_THEMES.some((theme) => theme.id === id)

export const isWorkerTheme = (id: string): boolean => id.includes('/')

export const keyOfTheme = (id: string): string =>
  isWorkerTheme(id) ? id : `${isOwn(id) ? OWN : SAVED}${id}`

export const themeOfKey = (key: string): string =>
  key.startsWith(OWN) || key.startsWith(SAVED)
    ? key.slice(key.indexOf(':') + 1)
    : key

/** Where a choice was kept before it followed the person. */
const FIELD = { light: 'lightTheme', dark: 'darkTheme' } as const
function keptBefore(mode: Mode): string | null {
  try {
    const id = JSON.parse(localStorage.getItem('iii-appearance') ?? '{}')[
      FIELD[mode]
    ]
    return isThemeId(id) && id !== OWN_LOOK ? keyOfTheme(id) : null
  } catch {
    return null
  }
}

const kindFor = (mode: Mode) =>
  createPartKind<OfferedColors>({
    entry: mode === 'light' ? partEntries.colorsLight : partEntries.colorsDark,
    standard: keyOfTheme(OWN_LOOK),
    plain: true,
    keptBefore: () => keptBefore(mode),
  })

export const colorKinds = { light: kindFor('light'), dark: kindFor('dark') }
const MODES = ['light', 'dark'] as const

/** Among the looks to choose from, for the modes it has colours for. Returns
 *  what takes it away. */
export function offerColors(
  theme: WorkerTheme,
  offer: Omit<OfferedColors, 'key' | 'title' | 'theme'> = {},
): () => void {
  const part = {
    ...offer,
    key: keyOfTheme(theme.id),
    title: theme.name,
    theme,
  }
  const offs = MODES.filter(
    (mode) => theme.id === OWN_LOOK || theme[mode],
  ).map((mode) => colorKinds[mode].offer(part))
  return () => {
    for (const off of offs) off()
  }
}

for (const theme of [{ id: OWN_LOOK, name: 'iii' }, ...BUILT_IN_THEMES]) {
  offerColors(theme)
}

/** The id of the theme chosen for `mode`, whether it is there or not. */
export const chosenTheme = (mode: Mode): string =>
  themeOfKey(colorKinds[mode].view().asked)

export type ChosenThemes = Partial<Record<Mode, string>>

export function chooseThemes(ids: ChosenThemes): void {
  for (const mode of MODES) {
    const id = ids[mode]
    if (id) colorKinds[mode].choose(keyOfTheme(id))
  }
}

export function subscribeColors(listener: () => void): () => void {
  const offs = MODES.map((mode) => colorKinds[mode].subscribe(listener))
  return () => {
    for (const off of offs) off()
  }
}

const bothViews = () =>
  MODES.map((mode) => {
    const { asked, offers } = colorKinds[mode].view()
    return [asked, ...offers.map((offer) => `${offer.key} ${offer.revision}`)]
  }).join('\n')

/** Draws again when a theme is chosen, or a worker brings or takes one. */
export const useColors = (): string =>
  useSyncExternalStore(subscribeColors, bothViews, bothViews)

/** The copy of a worker's colours that are chosen here: they are there before
 *  its script is, and stay while the worker is away. */
const COPIES_KEY = 'iii-worker-colors'

function readCopies(): Record<string, unknown> {
  try {
    const copies: unknown = JSON.parse(localStorage.getItem(COPIES_KEY) ?? '{}')
    return typeof copies === 'object' && copies !== null ? { ...copies } : {}
  } catch {
    return {}
  }
}

/** Every theme a worker offers now, for either mode. */
export function workerThemes(): WorkerTheme[] {
  const themes = MODES.flatMap((mode) => colorKinds[mode].view().offers)
    .map((offer) => offer.theme)
    .filter((theme) => isWorkerTheme(theme.id))
  return [...new Set(themes)]
}

/** What `parse` makes of the copy of `id`, for a worker that isn't there. */
export function copiedTheme<T>(
  id: string,
  parse: (value: unknown) => T | null,
): T | undefined {
  if (readPartChoice(id) === null) return undefined
  return parse(readCopies()[id]) ?? undefined
}

/** Keeps the copies in step with what is chosen and offered. */
export function keepCopies(): void {
  const chosen = MODES.map(chosenTheme).filter(isWorkerTheme)
  const before = readCopies()
  const offered = workerThemes()
  const next = Object.fromEntries(
    chosen.flatMap((id) => {
      const theme = offered.find((one) => one.id === id) ?? before[id]
      return theme ? [[id, theme]] : []
    }),
  )
  const text = JSON.stringify(next)
  if (text === JSON.stringify(before)) return
  try {
    if (chosen.length === 0) localStorage.removeItem(COPIES_KEY)
    else localStorage.setItem(COPIES_KEY, text)
  } catch {
    /* Without it the colours come with the worker's script. */
  }
}
