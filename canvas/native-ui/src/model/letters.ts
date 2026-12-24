/** How wide words are, before anything is drawn. */

/** In hundredths of the letters' size: Inter, semibold, measured. */
const INTER = {
  25: ' ',
  27: 'Iijl',
  32: '!,.:·',
  37: '()|/‘’\'"t',
  40: 'rf-1',
  52: '*?Ls',
  58: 'kxz7FJacevy',
  62: 'Eo2bdhnpu3gq',
  67: '64589#PBR0&STZ×+',
  73: 'KYADXCUVHG',
  77: 'NOQ',
  92: 'wmM',
  102: 'W@%…—',
}
const EM = new Map(
  Object.entries(INTER).flatMap(([em, all]) => [...all].map((one) => [one, Number(em) / 100] as const)),
)

export const wordsWidth = (words: string, size: number): number =>
  [...words].reduce((w, one) => w + (EM.get(one) ?? 1.02), 0) * size

export interface ButtonLook {
  icon?: boolean
  small?: boolean
}

/** What a button takes to say `words`, with letters `times` as large as usual. Nothing else of it grows. */
export const buttonWidth = (words: string, times: number, { icon, small }: ButtonLook = {}): number =>
  wordsWidth(words, small ? 12 : 14) * times + (small ? 20 : 32) + (icon ? 24 : 0)
