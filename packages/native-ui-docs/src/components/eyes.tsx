'use client'

import { useEffect } from 'react'

/** How far, in px, something has to be for a figure to look all the way to it. */
const FAR = 190

/** Turns every figure's eyes (Figure) to the pointer, and to what a finger touched. One for the page. */
export function Eyes() {
  useEffect(() => {
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return
    let x = window.innerWidth * 0.6
    let y = window.innerHeight * 0.6
    let frame = 0
    const look = () => {
      frame = 0
      for (const el of document.querySelectorAll<HTMLElement>('.fig:not([data-asleep])')) {
        const r = el.getBoundingClientRect()
        if (r.bottom < 0 || r.top > window.innerHeight || !r.width) continue
        const turn = (d: number) => Math.max(-1, Math.min(1, d / FAR)).toFixed(3)
        el.style.setProperty('--ex', turn(x - (r.left + r.width / 2)))
        el.style.setProperty('--ey', turn(y - (r.top + r.width / 2)))
      }
    }
    const ask = () => {
      frame ||= requestAnimationFrame(look)
    }
    const move = (e: PointerEvent) => {
      x = e.clientX
      y = e.clientY
      ask()
    }
    window.addEventListener('pointermove', move, { passive: true })
    window.addEventListener('pointerdown', move, { passive: true })
    window.addEventListener('scroll', ask, { passive: true })
    ask()
    return () => {
      cancelAnimationFrame(frame)
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerdown', move)
      window.removeEventListener('scroll', ask)
    }
  }, [])
  return null
}
