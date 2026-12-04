/**
 * The iii mark's one geometry, the designer's file (`iii-black.svg`): on an
 * 8 × 8 grid, three columns 2 wide with 1 between them, each a 2 × 2 dot over
 * a 2 × 5 stem with 1 between them, so the bounds are square. Every drawing of
 * the mark here takes its rectangles from this module, and
 * `.github/scripts/iii_mark.py check` fails CI on any that does not.
 */
export const III_MARK_VIEWBOX = '0 0 1075.74 1075.74'

/** The three dots, left to right. */
export const III_MARK_DOTS = [
  { x: 0, y: 0.05, width: 268.94, height: 268.94 },
  { x: 403.4, y: 0.05, width: 268.94, height: 268.94 },
  { x: 806.81, y: 0.05, width: 268.94, height: 268.94 },
] as const

/** The three stems, left to right. */
export const III_MARK_STEMS = [
  { x: 0, y: 403.45, width: 268.94, height: 672.24 },
  { x: 403.4, y: 403.45, width: 268.94, height: 672.24 },
  { x: 806.81, y: 403.45, width: 268.94, height: 672.24 },
] as const

/** The ™ beside the mark in the brand files, bottom right. */
export const III_MARK_TRADEMARK =
  'M1008.82,1025.81h-13.67v-6.06h34.68v6.06h-13.82v37.22h-7.19v-37.22ZM1043.08,1028.77v34.26h-6.77v-43.28h9.73l13.67,27.91,13.11-27.91h9.3v43.28h-7.05v-34.82l-13.39,27.77h-5.22l-13.39-27.21Z'
