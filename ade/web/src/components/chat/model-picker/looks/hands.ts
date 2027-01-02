/** For tests: how one sets an option in a look, by what is on the page. */
import type { PickerLookId } from '@/lib/model-picker-look'
import { LOOKS } from '.'
import { DRAWN } from './drawn'

export const EVERY: PickerLookId[] = LOOKS.map(({ id }) => id)

type Find = (selector: string) => HTMLElement | null

export const byText = (find: Find, group: string, text: string) =>
  [
    ...(find(`[role="radiogroup"][aria-label="${group}"]`)?.children ?? []),
  ].find((one) => one.textContent === text)

/** For a new look: a `hand.ts` in its folder, which carries the look's id. */
export interface Hand {
  /** What to press to turn an option on or off. */
  toggle: (find: Find, name: string, on: boolean) => Element | null | undefined
  fast: (find: Find, name: string) => Element | null | undefined
  /** What to press before the options are there. */
  reveal?: (find: Find) => Element | null | undefined
  /** Whether a model's speeds stand among its other options. */
  columnHasSpeed: boolean
  /** Where the levels are, in their order; the chosen one is on. */
  levels?: string
  /** It has every option's values in sight, and no menu for them. */
  hasNoMenus?: boolean
  /** What it says of a model without any. */
  none?: string
  /** What the rows that open something say. */
  rows?: {
    older: (open: boolean) => string
    all: (count: number) => string
    section: (name: string, count: number) => string
    away: (name: string, reason: string) => string
  }
}

const HANDS = import.meta.glob<{ hand: Hand }>('./*/hand.ts', { eager: true })

/** T3 Code's words, which its look and the line's have. */
const ROWS = {
  older: (open: boolean) => (open ? 'Show less' : 'Show more'),
  all: (count: number) => `All ${count} models`,
  section: (name: string, count: number) =>
    `${name}${count} ${count === 1 ? 'model' : 'models'}`,
  away: (name: string, reason: string) => `${name}Unavailable${reason}`,
}

export function handOf(look: PickerLookId, find: Find) {
  const offered = LOOKS.find(({ id }) => id === look)
  const hand = HANDS[`./${look}/hand.ts`]?.hand
  if (!hand) throw new Error(`${look} has no hand`)
  const there = (element: Element | null | undefined, what: string) => {
    if (!(element instanceof HTMLElement))
      throw new Error(`${what} is missing in ${look}`)
    return element
  }
  const levels = () => [
    ...document.querySelectorAll<HTMLElement>(
      hand.levels ?? '[data-effort-level]',
    ),
  ]
  const nameOf = (level: HTMLElement) =>
    level.dataset.effortLevel ?? level.textContent ?? ''
  return {
    list: offered && DRAWN[offered.id].list,
    rows: hand.rows ?? ROWS,
    hasNoMenus: hand.hasNoMenus === true,
    none: hand.none ?? 'No effort levels',
    levels: () => levels().map(nameOf),
    level: (name: string) =>
      there(
        levels().find((level) => nameOf(level) === name),
        name,
      ),
    chosenLevel: () => {
      const on = levels().find(
        (level) => (level.ariaChecked ?? level.ariaPressed) === 'true',
      )
      return on ? nameOf(on) : null
    },
    columnHasSpeed: hand.columnHasSpeed,
    /** Not `click()`: jsdom refuses that for anything in a disabled fieldset. */
    reveal: () => {
      hand
        .reveal?.(find)
        ?.dispatchEvent(
          new MouseEvent('click', { bubbles: true, cancelable: true }),
        )
    },
    toggle: (name: string, on: boolean) =>
      there(hand.toggle(find, name, on), name),
    fast: (name: string) => there(hand.fast(find, name), name),
  }
}
