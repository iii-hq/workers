/** How wide a text is before it is drawn, for the pieces that place their words themselves (catalogue 8). */

import { useCallback, useContext, useSyncExternalStore } from 'react'
import { OverlayContext } from './core'

/** The text roles those pieces use: size, line height, weight, face (tokens.css). */
export const ROLES = {
  body: [14, 20, 400, 'sans'],
  strong: [14, 20, 500, 'sans'],
  small: [12, 16, 400, 'sans'],
  smallStrong: [12, 16, 500, 'sans'],
  micro: [11, 14, 500, 'mono'],
  codeSmall: [11, 16, 400, 'code'],
  /** The number in the middle of a Ring: its size is the ring's to say. */
  number: [1, 1, 600, 'sans'],
} as const
export type MeasuredRole = keyof typeof ROLES

const VARS = { sans: '--nui-font-sans', mono: '--nui-font-ui-mono', code: '--nui-font-mono' }

let context: CanvasRenderingContext2D | null | undefined
/** Null where nothing is drawn (under jsdom): a width is then guessed. */
function canvas(): CanvasRenderingContext2D | null {
  if (context === undefined)
    context = typeof CanvasRenderingContext2D === 'undefined' ? null : document.createElement('canvas').getContext('2d')
  return context
}

// A face that comes after the first drawing makes every width another.
let faces = 0
const listeners = new Set<() => void>()
let heard = false
function subscribe(listener: () => void): () => void {
  if (!heard && typeof document !== 'undefined') {
    heard = true
    document.fonts?.addEventListener?.('loadingdone', () => {
      faces++
      for (const l of listeners) l()
    })
  }
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export type TextWidth = (text: string, role: MeasuredRole, size?: number) => number

/** `(text, role, size?)` → its width in px; another function once a face has loaded, so that what used it is redone. */
export function useTextWidth(): TextWidth {
  const root = useContext(OverlayContext)
  const loaded = useSyncExternalStore(
    subscribe,
    () => faces,
    () => 0,
  )
  // biome-ignore lint/correctness/useExhaustiveDependencies: a face that loaded is a reason to measure again
  return useCallback(
    (text, role, given) => {
      if (!text) return 0
      const [own, , weight, face] = ROLES[role]
      const size = given ?? own
      const spaced = role === 'micro' ? 0.06 * size * text.length : 0
      const ctx = canvas()
      if (!ctx) return text.length * size * (face === 'sans' ? 0.55 : 0.6) + spaced
      const family = root ? getComputedStyle(root).getPropertyValue(VARS[face]).trim() : ''
      // At 100 times a size of 1: a browser rounds the smallest ones.
      const scale = size < 8 ? 100 : 1
      ctx.font = `${weight} ${size * scale}px ${family || 'sans-serif'}`
      return ctx.measureText(text).width / scale + spaced
    },
    [root, loaded],
  )
}
