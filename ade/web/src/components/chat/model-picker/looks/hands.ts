/** For tests: how one sets an option in a look, by what is on the page. */
import type { PickerLookId } from '@/lib/model-picker-look'
import { LOOKS } from '.'

export const EVERY: PickerLookId[] = LOOKS.map(({ id }) => id)

type Find = (selector: string) => HTMLElement | null

const byText = (find: Find, group: string, text: string) =>
  [
    ...(find(`[role="radiogroup"][aria-label="${group}"]`)?.children ?? []),
  ].find((one) => one.textContent === text)

const HANDS: Record<
  PickerLookId,
  {
    /** What to press to turn an option on or off. */
    toggle: (
      find: Find,
      name: string,
      on: boolean,
    ) => Element | null | undefined
    fast: (find: Find, name: string) => Element | null | undefined
    /** What to press before the options are there. */
    reveal?: (find: Find) => Element | null | undefined
    /** Whether a model's speeds stand among its other options. */
    columnHasSpeed: boolean
    /** Where the levels are, in their order; the chosen one is on. */
    levels?: string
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
> = {
  classic: {
    toggle: (find, name) => find(`[role="switch"][aria-label="${name}"]`),
    fast: (find, name) =>
      find(`[role="switch"][aria-label="${name}"]`) ??
      byText(find, name, 'Fast'),
    reveal: (find) =>
      find('[data-model-picker-effort] button[aria-expanded="false"]'),
    columnHasSpeed: true,
    levels: '[data-effort-stops] button',
    none: 'Fixed for this model',
    rows: {
      older: () => 'Older models',
      all: (count) => `All models${count}`,
      section: (name, count) => `${name}${count}`,
      away: (name, reason) => `${name}: ${reason}`,
    },
  },
  iii: {
    toggle: (find, name, on) => byText(find, name, on ? 'On' : 'Off'),
    fast: (find, name) => byText(find, name, 'Fast'),
    columnHasSpeed: true,
  },
  t3: {
    toggle: (find, name) =>
      find(`[role="switch"][aria-label="${name}"]`) ??
      [
        ...(
          find('[data-model-picker-docked]') ?? document.body
        ).querySelectorAll('button[aria-pressed]'),
      ].find((one) => one.textContent === name),
    fast: (find, name) => byText(find, name, 'Fast'),
    columnHasSpeed: false,
  },
}

/** T3 Code's words, which its look and the line's have. */
const ROWS = {
  older: (open: boolean) => (open ? 'Show less' : 'Show more'),
  all: (count: number) => `All ${count} models`,
  section: (name: string, count: number) =>
    `${name}${count} ${count === 1 ? 'model' : 'models'}`,
  away: (name: string, reason: string) => `${name}Unavailable${reason}`,
}

export function handOf(look: PickerLookId, find: Find) {
  const hand = HANDS[look]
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
    list: LOOKS.find(({ id }) => id === look)?.look.list,
    rows: hand.rows ?? ROWS,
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
    reveal: () => hand.reveal?.(find) as HTMLElement | null | undefined,
    toggle: (name: string, on: boolean) =>
      there(hand.toggle(find, name, on), name),
    fast: (name: string) => there(hand.fast(find, name), name),
  }
}
