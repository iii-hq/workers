import { byText, type Hand } from '../hands'

export const hand: Hand = {
  toggle: (find, name) => find(`[role="switch"][aria-label="${name}"]`),
  fast: (find, name) =>
    find(`[role="switch"][aria-label="${name}"]`) ?? byText(find, name, 'Fast'),
  reveal: (find) => find('details:not([open]) > summary'),
  columnHasSpeed: true,
  hasNoMenus: true,
  levels: '[data-effort-stops] button',
  none: 'Fixed for this model',
  rows: {
    older: () => 'Older models',
    all: (count) => `All models${count}`,
    section: (name, count) => `${name}${count}`,
    away: (name, reason) => `${name}: ${reason}`,
  },
}
