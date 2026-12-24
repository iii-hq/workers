// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { Ago, NextRun } from '../../../ui/src/catalog/clock'

/** The live texts of the ADE's Functions and Observers pages. */
const START = new Date(2026, 9, 26, 12, 1, 0).getTime()
let host: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({ now: START })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  expect(vi.getTimerCount()).toBe(0)
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})
const show = (node: ReactNode) => act(() => root.render(node))
const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms))

it('an age counts by itself', () => {
  show(<Ago atMs={START} />)
  expect(host.textContent).toBe('just now')
  wait(25_000)
  expect(host.textContent).toBe('25s ago')
})

it('the next run is the first of all schedules, and moves on after it', () => {
  show(<NextRun expressions={['0 0 * * * *', 'nonsense', '0 */10 * * * *']} />)
  expect(host.textContent).toBe('in 9 min')
  wait(8 * 60_000 + 30_000)
  expect(host.textContent).toBe('in 30 s')
  wait(35_000)
  expect(host.textContent).toBe('in 10 min')
})
