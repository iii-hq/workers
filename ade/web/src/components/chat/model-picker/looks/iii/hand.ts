import { byText, type Hand } from '../hands'

export const hand: Hand = {
  toggle: (find, name, on) => byText(find, name, on ? 'On' : 'Off'),
  fast: (find, name) => byText(find, name, 'Fast'),
  columnHasSpeed: true,
}
