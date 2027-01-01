// After T3 Code's `stage.tsx`: see NOTICE.

import type { CSSProperties } from 'react'

import { CARD_INSET } from './scene'

/* The height of Button's `touch` size, and the least width of a control in the grid. */
export const TOUCH = 44
export const FRAME_PAIR_WIDTH = 2 * TOUCH + 2
export const MIN_GRID_WIDTH = 2 * TOUCH + FRAME_PAIR_WIDTH + 2 * 8

export const clamp = (lo: number, v: number, hi: number) => Math.min(hi, Math.max(lo, v))
export const cssVars = (vars: Record<string, string | number>): CSSProperties => vars as unknown as CSSProperties
export const d = (ms: number): CSSProperties => cssVars({ '--d': `${ms}ms` })

/** The screen, and the sizes slides take from it. */
export interface Vp {
  readonly w: number
  readonly h: number
  readonly m: number
  readonly portrait: boolean
  /** Where a slide's sentence starts: below the top edge of the pane. */
  readonly top: number
}

export function metrics(w: number, h: number): Vp {
  const portrait = w < h
  return {
    w,
    h,
    portrait,
    m: clamp(24, w * 0.044, 88),
    top: Math.round(portrait ? clamp(40, h * 0.074, 80) : clamp(34, h * 0.07, 80)),
  }
}

export const transportBottom = (h: number) => clamp(14, h * 0.03, 28)

/** The size of the sentence over the card. */
export const captionSize = ({ w, h, portrait }: Vp) =>
  Math.round(portrait ? clamp(26, w * 0.082, 52) : clamp(26, Math.min(w * 0.032, h * 0.062), 60))

export function finaleLayout(v: Vp) {
  const { w, h, m, portrait } = v
  const bar = !portrait && w >= 820
  const gap = Math.round(clamp(10, h * 0.018, 18))
  const controlsBottom = transportBottom(h)
  const top = Math.round(clamp(16, h * 0.032, 34) + gap + captionSize(v) * 1.1 + gap)
  const ctlGap = 10
  const bottom = Math.round(controlsBottom + ctlGap + (bar ? TOUCH : TOUCH * 2 + 8 + 4))
  const side = portrait ? 16 : m
  const card = portrait ? CARD_INSET.port : CARD_INSET.land
  const aspect = card.width / card.height
  // In a pane with hardly any height the card gives way, and never the controls below it.
  const cw = Math.max(1, Math.floor(Math.min(w - 2 * side, (h - top - bottom) * aspect)))
  const ch = portrait ? cw / aspect : Math.round(cw / aspect)
  const cx = (w - cw) / 2
  const cy = Math.round(top + (h - top - bottom - ch) / 2)
  const edge = portrait ? cx + (cw * card.pad) / card.width : Math.round(Math.max(side, Math.min(cx, w / 2 - 420)))
  // The controls are as wide as the card, but never too narrow to press.
  const gridEdge = Math.min(portrait ? edge : cx, (w - MIN_GRID_WIDTH) / 2)
  return { bar, cw, ch, cx, cy, edge, gridEdge, ctlBottom: Math.round(controlsBottom) }
}

export function smoothPath(pts: readonly (readonly [number, number])[]): string {
  // Between a steep fall and a flat stretch the curve would swing below its lowest point.
  const lowest = Math.max(...pts.map(([, y]) => y))
  const y = (value: number) => Math.min(value, lowest).toFixed(1)
  let out = `M${pts[0]![0]},${pts[0]![1]}`
  for (let i = 0; i < pts.length - 1; i++) {
    const p0 = pts[Math.max(0, i - 1)]!
    const p1 = pts[i]!
    const p2 = pts[i + 1]!
    const p3 = pts[Math.min(pts.length - 1, i + 2)]!
    out += ` C${(p1[0] + (p2[0] - p0[0]) / 6).toFixed(1)},${y(p1[1] + (p2[1] - p0[1]) / 6)} ${(
      p2[0] - (p3[0] - p1[0]) / 6
    ).toFixed(1)},${y(p2[1] - (p3[1] - p1[1]) / 6)} ${p2[0].toFixed(1)},${p2[1].toFixed(1)}`
  }
  return out
}

const reducedMotion = () =>
  typeof window !== 'undefined' && typeof window.matchMedia === 'function'
    ? window.matchMedia('(prefers-reduced-motion: reduce)')
    : undefined

export const prefersReducedMotion = (): boolean => reducedMotion()?.matches ?? false

/** Calls back when the person asks for less motion while the page is open. */
export function onReducedMotion(asked: () => void): () => void {
  const query = reducedMotion()
  const changed = () => query?.matches && asked()
  query?.addEventListener('change', changed)
  return () => query?.removeEventListener('change', changed)
}
