/** For tests: how one sets an option in a look, by what is on the page. */
import type { PickerLookId } from '@/lib/model-picker-look'

export const BOTH: PickerLookId[] = ['iii', 't3']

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
    /** Whether a model's speeds stand among its other options. */
    columnHasSpeed: boolean
  }
> = {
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

export function handOf(look: PickerLookId, find: Find) {
  const hand = HANDS[look]
  const there = (element: Element | null | undefined, what: string) => {
    if (!(element instanceof HTMLElement))
      throw new Error(`${what} is missing in ${look}`)
    return element
  }
  return {
    columnHasSpeed: hand.columnHasSpeed,
    toggle: (name: string, on: boolean) =>
      there(hand.toggle(find, name, on), name),
    fast: (name: string) => there(hand.fast(find, name), name),
  }
}
