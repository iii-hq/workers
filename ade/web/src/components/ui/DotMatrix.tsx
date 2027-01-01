import type { CSSProperties } from 'react'
import type { RowActivity } from '@/lib/chat-row-activity'
import { cn } from '@/lib/utils'
import './dot-matrix.css'

/**
 * A 5×5 LED dot matrix that says what a chat is doing: the dim grid is always
 * there, and the lit dots draw one pattern per state. All motion is CSS
 * (opacity on 25 dots); every pattern has a still frame that reads on its own
 * for reduced motion.
 */

const SIZE = 5
const at = (r: number, c: number) => r * SIZE + c
const ALL = Array.from({ length: SIZE * SIZE }, (_, i) => i)
const row = (i: number) => Math.floor(i / SIZE)
const col = (i: number) => i % SIZE

type Tone = 'blue' | 'amber' | 'red' | 'green' | 'grey'

/**
 * How the lit dots move. `comet`: a bright head runs along `on` in phase
 * order with a fading tail. `breathe`: each dot swells and settles, offset by
 * phase. `flicker`: glitchy, uneven blinks. `draw`: dots light once, in
 * phase order, and stay. `still`: no motion.
 */
type Mode = 'comet' | 'breathe' | 'flicker' | 'draw' | 'still'

interface Pattern {
  tone: Tone
  mode: Mode
  /** One cycle, in ms. */
  duration: number
  /** Animated dots and their phase in the cycle (0..1). */
  on: ReadonlyArray<readonly [cell: number, phase: number]>
  /** Dots lit steadily (the shape that stays when motion is reduced). */
  lit?: readonly number[]
  /** Brightness of the unlit grid. */
  base?: number
}

/** The ring, clockwise from twelve o'clock. */
const RING = [
  at(0, 1),
  at(0, 2),
  at(0, 3),
  at(1, 4),
  at(2, 4),
  at(3, 4),
  at(4, 3),
  at(4, 2),
  at(4, 1),
  at(3, 0),
  at(2, 0),
  at(1, 0),
]
const ringPhases = RING.map((cell, k) => [cell, k / RING.length] as const)

/** Per-column offsets so the function bars rise out of step. */
const BAR_OFFSETS = [0, 0.42, 0.18, 0.66, 0.3]

const manhattan = (i: number) => Math.abs(row(i) - 2) + Math.abs(col(i) - 2)
const chebyshev = (i: number) =>
  Math.max(Math.abs(row(i) - 2), Math.abs(col(i) - 2))

const X_CELLS = ALL.filter((i) => row(i) === col(i) || row(i) + col(i) === 4)
const CHECK = [at(2, 0), at(3, 1), at(2, 2), at(1, 3), at(0, 4)]
const EYE = [
  at(1, 1),
  at(1, 2),
  at(1, 3),
  at(2, 0),
  at(2, 4),
  at(3, 1),
  at(3, 2),
  at(3, 3),
]
const HOURGLASS = ALL.filter(
  (i) => Math.abs(col(i) - 2) <= Math.abs(row(i) - 2),
)
const STOP = ALL.filter((i) => chebyshev(i) <= 1)

/** A diamond ripples out from the centre: a call for the reader. */
const CALL: Pattern = {
  tone: 'amber',
  mode: 'breathe',
  duration: 1600,
  on: ALL.filter((i) => manhattan(i) <= 2).map((i) => [i, manhattan(i) / 6]),
}

/** A fixed scramble (not Math.random) so server and client render alike. */
const scramble = (i: number) => ((i * 37 + 11) % 23) / 23

export const PATTERNS: Record<RowActivity, Pattern> = {
  // A comet orbits the ring, as a spinner does.
  thinking: { tone: 'blue', mode: 'comet', duration: 1100, on: ringPhases },
  // Rising streaks: each column fires bottom-up, out of step with the next.
  functions: {
    tone: 'blue',
    mode: 'comet',
    duration: 1000,
    on: ALL.map((i) => [i, (BAR_OFFSETS[col(i)] + (4 - row(i)) * 0.07) % 1]),
  },
  // A diagonal sweep: the turn gathering itself for the next step.
  preparing: {
    tone: 'blue',
    mode: 'comet',
    duration: 1300,
    on: ALL.map((i) => [i, ((row(i) + col(i)) / 8) * 0.7]),
  },
  // The thinking ring, slowed down and grey: in a turn, but waiting.
  pending: { tone: 'grey', mode: 'comet', duration: 2200, on: ringPhases },
  // Rows fold in toward the middle line.
  compacting: {
    tone: 'blue',
    mode: 'breathe',
    duration: 1600,
    on: ALL.map((i) => [i, (2 - Math.abs(row(i) - 2)) * 0.22]),
  },
  // Outside in, in grey: the lights going out.
  stopping: {
    tone: 'grey',
    mode: 'breathe',
    duration: 1000,
    on: ALL.map((i) => [i, ((2 - chebyshev(i)) / 2) * 0.5]),
  },
  approval: CALL,
  question: CALL,
  form: CALL,
  action: CALL,
  // The observer's eye: a steady outline, a slow-breathing pupil.
  observer: {
    tone: 'grey',
    mode: 'breathe',
    duration: 2600,
    on: [[at(2, 2), 0]],
    lit: EYE,
    base: 0.14,
  },
  // An hourglass, standing still: it goes on when the limit resets.
  limited: {
    tone: 'amber',
    mode: 'still',
    duration: 0,
    on: [],
    lit: HOURGLASS,
  },
  // The same hourglass in grey, breathing: it goes on by itself.
  'limit-wait': {
    tone: 'grey',
    mode: 'breathe',
    duration: 2600,
    on: [[at(2, 2), 0]],
    lit: HOURGLASS,
  },
  // A steady ✕ under a glitch of uneven flicker.
  error: {
    tone: 'red',
    mode: 'flicker',
    duration: 1700,
    on: ALL.filter((i) => !X_CELLS.includes(i)).map((i) => [i, scramble(i)]),
    lit: X_CELLS,
  },
  // A check mark draws itself once, then stays.
  finished: {
    tone: 'green',
    mode: 'draw',
    duration: 420,
    on: CHECK.map((cell, k) => [cell, k / CHECK.length]),
    lit: CHECK,
  },
  // A stop square.
  stopped: { tone: 'grey', mode: 'still', duration: 0, on: [], lit: STOP },
  inactive: { tone: 'grey', mode: 'still', duration: 0, on: [], base: 0.16 },
  idle: { tone: 'grey', mode: 'still', duration: 0, on: [] },
}

/**
 * A harness drawn in dots, so the glyph can say who runs a chat in the same
 * language that says what it is doing: the shape is the harness, the colour
 * and motion are the state. Cells are row-major on the 5×5 grid.
 */
export const HARNESS_SHAPES: Readonly<Record<string, readonly number[]>> = {
  // Claude's spark: the asterisk's eight rays.
  'claude-code': ALL.filter(
    (i) =>
      (row(i) === 2 ||
        col(i) === 2 ||
        row(i) === col(i) ||
        row(i) + col(i) === 4) &&
      !(chebyshev(i) === 1 && (row(i) === 2 || col(i) === 2)),
  ),
  // OpenAI's knot, as a ring with its centre.
  codex: [...RING, at(2, 2)],
  // Cursor's cube, as a diamond with its centre.
  cursor: [...ALL.filter((i) => manhattan(i) === 2), at(2, 2)],
  // OpenCode's frame.
  opencode: [...ALL.filter((i) => chebyshev(i) === 2), at(2, 2)],
  // Pi's π: a bar over two legs.
  pi: [
    at(1, 0),
    at(1, 1),
    at(1, 2),
    at(1, 3),
    at(1, 4),
    at(2, 1),
    at(3, 1),
    at(4, 1),
    at(2, 3),
    at(3, 3),
    at(4, 3),
  ],
}

/** The cells of a shape in orbit order (by angle round the centre). */
const orbit = (cells: readonly number[]) =>
  [...cells].sort(
    (a, b) =>
      Math.atan2(row(a) - 2, col(a) - 2) - Math.atan2(row(b) - 2, col(b) - 2),
  )

/** The state's pattern, redrawn on a harness's shape: its tone and its kind
 *  of motion, over the shape's dots. */
function onShape(activity: RowActivity, shape: readonly number[]): Pattern {
  const base = PATTERNS[activity]
  const ordered = orbit(shape)
  const phased = ordered.map((cell, k) => [cell, k / ordered.length] as const)
  switch (base.mode) {
    case 'comet':
      return { ...base, on: phased }
    case 'breathe':
      return { ...base, on: phased.map(([c, p]) => [c, p * 0.6] as const) }
    case 'flicker':
      return {
        ...base,
        lit: shape,
        on: ALL.filter((i) => !shape.includes(i)).map((i) => [i, scramble(i)]),
      }
    case 'draw':
      return { ...base, on: phased, lit: shape }
    default:
      return {
        ...base,
        on: [],
        lit: shape,
        base: activity === 'inactive' ? 0.1 : 0.14,
      }
  }
}

interface DotMatrixProps {
  activity: RowActivity
  /** Draw the state on a harness's shape (`HARNESS_SHAPES`). */
  shape?: readonly number[]
  className?: string
  /** Native tooltip. */
  title?: string
}

export function DotMatrix({
  activity,
  shape,
  className,
  title,
}: DotMatrixProps) {
  const pattern = shape ? onShape(activity, shape) : PATTERNS[activity]
  const phases = new Map(pattern.on)
  const lit = new Set(pattern.lit)
  return (
    <span
      className={cn('dot-matrix', className)}
      data-activity={activity}
      data-shape={shape ? '' : undefined}
      data-tone={pattern.tone}
      data-mode={pattern.mode}
      // Decorative: the row's accessible name carries the state.
      aria-hidden
      title={title}
      // An absent base keeps the stylesheet's (React drops undefined).
      style={
        {
          '--dm-duration': `${pattern.duration}ms`,
          '--dm-base':
            pattern.base === undefined ? undefined : `${pattern.base}`,
        } as CSSProperties
      }
    >
      {ALL.map((cell) => {
        const phase = phases.get(cell)
        const on = phase !== undefined
        // A negative delay starts each dot mid-cycle, so a dot of phase p
        // peaks p of the way through the cycle and the pattern is already
        // moving on the first frame. `draw` lights once, in phase order.
        const delay =
          pattern.mode === 'draw'
            ? (phase ?? 0) * pattern.duration
            : -(1 - (phase ?? 0)) * pattern.duration
        const flicker = on && pattern.mode === 'flicker'
        return (
          <i
            key={cell}
            data-on={on || undefined}
            data-lit={lit.has(cell) || undefined}
            // An unlit dot sets neither; a flickering one runs at its own pace.
            style={
              {
                '--dm-delay': on ? `${Math.round(delay)}ms` : undefined,
                '--dm-dot-duration': flicker
                  ? `${Math.round(pattern.duration * (0.7 + (phase ?? 0) * 0.9))}ms`
                  : undefined,
              } as CSSProperties
            }
          />
        )
      })}
    </span>
  )
}
