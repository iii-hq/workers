import {
  apartAsSeen,
  type Color,
  contrast,
  flatten,
  onScreen,
  readableOn,
  type Seen,
  seenWithoutRedGreen,
} from './color'
import { BLACK, type Colors, type Contrast, type Mode, WHITE } from './palette'

/** A failure stays red, a warning amber and a success green in every theme:
 *  the hues each may have, and the one it gets otherwise. */
const MEANINGS = {
  destructive: { from: 5, to: 40, hue: 25 },
  warning: { from: 55, to: 100, hue: 65 },
  success: { from: 130, to: 170, hue: 149 },
} as const
type Meaning = keyof typeof MEANINGS

/** Below this a colour says nothing any more: a red is pink, an amber white. */
const LEAST_CHROMA = 0.1
/** Where the three are looked for, from the dark to the light end. */
const RANGE = { light: [0.3, 0.68], dark: [0.56, 0.92] } as const
const STEP = 0.02

/** Failed and fine are told apart at a glance by somebody who can't tell red
 *  from green (iii's own are 0.01 apart in the dark, 0.05 in the light);
 *  amber has what iii's own has beside the two. */
const DANGER_APART = 0.1
const WARNING_APART = 0.06

/** The washes red words lie on (badge.tsx, button.tsx) and what they need
 *  there: 4.5 on a button at rest; on a badge and under the pointer what
 *  iii's own look has, or red would have to turn pink. */
type Washes = readonly (readonly [alpha: number, least: number])[]
const ON_BADGE: Record<Mode, Washes> = {
  light: [[0.1, 4]],
  dark: [[0.2, 4]],
}
const ON_BUTTON: Record<Mode, Washes> = {
  light: [
    [0.1, 4.5],
    [0.15, 3.9],
  ],
  dark: [
    [0.15, 4.5],
    [0.25, 3.9],
  ],
}

/** `bg-ok-muted` and `bg-warn-muted`: a badge in its own wash. */
const OWN_WASH: Record<Exclude<Meaning, 'destructive'>, Washes> = {
  warning: [[0.12, 4.5]],
  success: [[0.12, 3]],
}

interface Candidate {
  color: Color
  /** A red's ink: the same red, made readable on red washes. */
  ink: Color
  seen: readonly Seen[]
  /** How far it is from what the theme asked for, and what it lacks. */
  cost: number
}

/**
 * Failed, warning and fine, each as near to the theme's own shade as it can
 * be while all three read, keep their colour and differ from each other, by
 * lightness where red and green look the same. They are placed together: one
 * after the other, the last would get whatever is left.
 */
export function placeMeanings(
  colors: Colors,
  grounds: readonly Color[],
  mode: Mode,
  setting: Contrast,
): void {
  const greenLeast = setting === 'more' ? 4.5 : 3
  const reds = candidates(colors, 'destructive', grounds, mode, 4.5)
  const ambers = candidates(colors, 'warning', grounds, mode, 4.5)
  const greens = candidates(colors, 'success', grounds, mode, greenLeast)

  let best = { cost: Number.POSITIVE_INFINITY, red: reds[0] }
  let amberOf = ambers[0]
  let greenOf = greens[0]
  const lack = (one: Candidate, other: Candidate, enough: number) => {
    const distances = one.seen.flatMap((a) =>
      other.seen.map((b) => apartAsSeen(a, b)),
    )
    return 40 * Math.max(0, enough - Math.min(...distances))
  }
  // Each pair is measured once; the triples only add up.
  const redGreen = reds.map((red) =>
    greens.map((green) => lack(red, green, DANGER_APART)),
  )
  const redAmber = reds.map((red) =>
    ambers.map((amber) => lack(red, amber, WARNING_APART)),
  )
  const greenAmber = greens.map((green) =>
    ambers.map((amber) => lack(green, amber, WARNING_APART)),
  )
  reds.forEach((red, r) => {
    greens.forEach((green, g) => {
      const soFar = red.cost + green.cost + redGreen[r][g]
      if (soFar >= best.cost) return
      ambers.forEach((amber, a) => {
        const cost = soFar + amber.cost + redAmber[r][a] + greenAmber[g][a]
        if (cost >= best.cost) return
        best = { cost, red }
        amberOf = amber
        greenOf = green
      })
    })
  })

  colors.destructive = best.red.color
  colors['destructive-ink'] = best.red.ink
  colors.warning = amberOf.color
  colors.success = greenOf.color
  if (contrast(colors['destructive-foreground'], colors.destructive) < 4.5) {
    const white = contrast(WHITE, colors.destructive)
    const black = contrast(BLACK, colors.destructive)
    colors['destructive-foreground'] = white >= black ? WHITE : BLACK
  }
}

function candidates(
  colors: Colors,
  role: Meaning,
  grounds: readonly Color[],
  mode: Mode,
  least: number,
): Candidate[] {
  const { from, to, hue } = MEANINGS[role]
  const { L, C, h } = colors[role]
  const at = ((h % 360) + 360) % 360
  const keeps = C >= LEAST_CHROMA && at >= from && at <= to
  const [darkest, lightest] = RANGE[mode]
  const wanted: Color = {
    L: Math.min(lightest, Math.max(darkest, L)),
    C: keeps ? C : Math.max(0.17, C),
    h: keeps ? h : hue,
    alpha: 1,
  }
  const found: Candidate[] = []
  const steps = Math.ceil((lightest - darkest) / STEP)
  for (let step = -steps; step <= steps; step += 1) {
    const color = { ...wanted, L: wanted.L + step * STEP }
    if (color.L < darkest || color.L > lightest) continue
    if (grounds.some((ground) => contrast(color, ground) < least)) continue
    found.push(
      candidate(color, role, grounds, mode, Math.abs(color.L - wanted.L)),
    )
  }
  if (found.length > 0) return found
  const color = readableOn(wanted, grounds, least, mode)
  return [candidate(color, role, grounds, mode, 0)]
}

function candidate(
  color: Color,
  role: Meaning,
  grounds: readonly Color[],
  mode: Mode,
  moved: number,
): Candidate {
  const faded = 10 * Math.max(0, LEAST_CHROMA - onScreen(color).C)
  if (role !== 'destructive') {
    return {
      color,
      ink: color,
      seen: [seenWithoutRedGreen(color)],
      cost: moved + faded + missing(color, color, grounds, OWN_WASH[role]),
    }
  }
  const step = mode === 'dark' ? STEP / 2 : -STEP / 2
  let ink = color
  for (let tries = 0; tries < 20; tries += 1) {
    if (missing(ink, color, grounds, ON_BUTTON[mode]) === 0) break
    ink = { ...ink, L: ink.L + step }
  }
  return {
    color,
    ink,
    seen: [seenWithoutRedGreen(color), seenWithoutRedGreen(ink)],
    cost:
      moved +
      faded +
      10 * Math.max(0, LEAST_CHROMA - onScreen(ink).C) +
      missing(color, color, grounds, ON_BADGE[mode]) +
      missing(ink, color, grounds, ON_BUTTON[mode]),
  }
}

/** By how much `words` miss what they need on the washes of `red`. */
function missing(
  words: Color,
  red: Color,
  grounds: readonly Color[],
  washes: Washes,
): number {
  let most = 0
  for (const [alpha, least] of washes) {
    for (const ground of grounds) {
      const wash = flatten({ ...red, alpha }, ground)
      most = Math.max(most, least - contrast(words, wash))
    }
  }
  return most
}
