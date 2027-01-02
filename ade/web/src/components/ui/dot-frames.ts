/**
 * The moving dots of a `DotMatrix`, drawn once as a strip of frames. The strip
 * is one element and only slides, which the browser does without painting.
 * Twenty-five dots with animations of their own kept the page repainting for
 * as long as one chat was working.
 */

export type DotMode = 'comet' | 'breathe' | 'draw' | 'still'

/** A frame's width and height: the 16px grid with room for the dots' glow. */
export const FRAME = 24
const ROOM = (FRAME - 16) / 2
/** About how long a frame stands, in ms. */
const FRAME_MS = 45
const DRAW_MS = 260
/** The unlit grid shows through; a dot is drawn over it only when brighter. */
const GRID = 0.2
/** Opacities are drawn in this many steps, each a path of its own. */
const LEVELS = 12

export interface DotFrames {
  frames: number
  /** One cycle, or for `draw` the one time it runs. */
  duration: number
  paths: { opacity: number; hot: boolean; d: string }[]
}

interface Light {
  opacity: number
  /** The bright head of a pattern. */
  hot?: boolean
  size?: number
}

const between = (from: number, to: number, at: number) =>
  from + (to - from) * at
const easeInOut = (t: number) => (1 - Math.cos(Math.PI * t)) / 2

/** How bright a dot is `at` (0..1) of its cycle. */
function light(mode: 'comet' | 'breathe', at: number): Light {
  if (mode === 'comet') {
    if (at < 0.08) return { opacity: 1, hot: at < 0.05 }
    if (at < 0.3) return { opacity: between(1, 0.55, (at - 0.08) / 0.22) }
    if (at < 0.55) return { opacity: between(0.55, GRID, (at - 0.3) / 0.25) }
    return { opacity: GRID }
  }
  if (at < 0.45)
    return { opacity: between(GRID, 1, easeInOut(at / 0.45)), hot: at > 0.36 }
  if (at < 0.6)
    return {
      opacity: between(1, 0.85, easeInOut((at - 0.45) / 0.15)),
      hot: at < 0.5,
    }
  return { opacity: between(0.85, GRID, easeInOut((at - 0.6) / 0.4)) }
}

/** A round dot of the 5×5 grid as a piece of a path. */
export function dotPath(cell: number, x = 0, y = 0, size = 1): string {
  const cx = x + 1 + (cell % 5) * 3.5
  const cy = y + 1 + Math.floor(cell / 5) * 3.5
  const r = Math.round(size * 100) / 100
  return `M${cx - r} ${cy}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0`
}

/** The last frame stands still by itself, for whoever wants less motion. */
export function dotFrames(
  mode: DotMode,
  duration: number,
  on: ReadonlyArray<readonly [cell: number, phase: number]>,
): DotFrames | null {
  if (mode === 'still' || on.length === 0) return null
  const total = mode === 'draw' ? duration + DRAW_MS : duration
  const frames = Math.round(total / FRAME_MS)
  const paths = new Map<string, { opacity: number; hot: boolean; d: string }>()
  const add = (frame: number, cell: number, { opacity, hot, size }: Light) => {
    const over = 1 - (1 - opacity) / (1 - GRID)
    const level = Math.round(over * LEVELS)
    if (level <= 0) return
    const key = `${level}${hot ? 'h' : ''}`
    const path = paths.get(key) ?? {
      opacity: level / LEVELS,
      hot: !!hot,
      d: '',
    }
    path.d += dotPath(cell, frame * FRAME + ROOM, ROOM, size)
    paths.set(key, path)
  }
  for (const [cell, phase] of on) {
    for (let frame = 0; frame < frames; frame++) {
      if (mode === 'draw') {
        const since = (frame / (frames - 1)) * total - phase * duration
        const at = Math.min(Math.max(since / DRAW_MS, 0), 1)
        const eased = 1 - (1 - at) ** 3
        add(frame, cell, {
          opacity: between(GRID, 0.95, eased),
          size: between(0.4, 1, eased),
        })
      } else {
        const at = (frame / frames + 1 - phase) % 1
        add(frame, cell, light(mode, at))
      }
    }
    if (mode !== 'draw') add(frames, cell, { opacity: 0.6 })
  }
  return { frames, duration: total, paths: [...paths.values()] }
}
