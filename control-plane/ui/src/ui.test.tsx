// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Age, MemBar } from './ui'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const NOW = new Date('2026-01-02T12:00:00Z').getTime()
let root: Root
let box: HTMLElement

beforeEach(() => {
  vi.useFakeTimers({ now: NOW })
  box = document.createElement('div')
  root = createRoot(box)
})
afterEach(() => {
  act(() => root.unmount())
  vi.useRealTimers()
})

describe('Age', () => {
  it('says the age in the words of the page, and moves on by itself', () => {
    act(() => root.render(<Age at={NOW - 3 * 60_000} />))
    expect(box.textContent).toBe('3 min')
    act(() => void vi.advanceTimersByTime(2 * 60_000))
    expect(box.textContent).toBe('5 min')
  })

  it('draws nothing without a moment', () => {
    act(() => root.render(<Age at={null} />))
    expect(box.textContent).toBe('')
  })
})

describe('MemBar', () => {
  const piece = () => box.querySelector<HTMLElement>('.nui-meter-piece:not(.nui-meter-track)')

  it('fills by the share in use, in the colour of a warning when it is one', () => {
    act(() => root.render(<MemBar fraction={0.6} />))
    // Less the 2 px between it and the track.
    expect(piece()?.style.width).toBe('59.625%')
    expect(piece()?.style.background).toContain('--color-ink-faint')
    act(() => root.render(<MemBar fraction={0.9} warn />))
    expect(piece()?.style.background).toContain('--color-warn')
  })

  it('is an empty track before the first reading', () => {
    act(() => root.render(<MemBar fraction={null} />))
    expect(box.querySelector('.nui-meter-track')).not.toBeNull()
    expect(piece()).toBeNull()
  })
})
