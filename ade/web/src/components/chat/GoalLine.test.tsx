// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Goal, GoalWord } from '@/lib/goal'
import { GoalLine } from './GoalLine'

let host: HTMLElement
let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const goal: Goal = {
  objective: 'All tests pass',
  status: 'active',
  turn: 4,
  maxTurns: 25,
  startedAt: 1,
  checks: 3,
  costUsd: 0.01,
  found: 'Two tests fail.',
}
const show = (over: Partial<Goal>, onChange?: (w: GoalWord) => Promise<void>) =>
  act(async () =>
    root.render(
      <GoalLine goal={{ ...goal, ...over }} working onChange={onChange} />,
    ),
  )
const button = (label: string) =>
  host.querySelector<HTMLButtonElement>(`[aria-label="${label} the goal"]`)
const press = (label: string) => act(async () => button(label)?.click())

it('shows the turn it is at, and pauses once however often it is pressed', async () => {
  let done = () => {}
  const change = vi.fn(() => new Promise<void>((resolve) => (done = resolve)))
  await show({}, change)
  expect(host.textContent).toContain('Pursuing goal · turn 4 of 25')
  expect(host.textContent).toContain('All tests pass')
  expect(button('Resume')).toBeNull()
  const pause = button('Pause')
  pause?.focus()
  await press('Pause')
  await press('Pause')
  expect(change).toHaveBeenCalledExactlyOnceWith('pause')
  await act(async () => done())
  // The keyboard stays where it is when the button changes.
  await show({ status: 'paused' }, change)
  expect(button('Resume')).toBe(pause)
  expect(document.activeElement).toBe(pause)
  await press('Clear')
  expect(change).toHaveBeenLastCalledWith('clear')
})

it('offers to resume only a paused goal', async () => {
  const change = vi.fn(async () => {})
  await show({ status: 'paused', message: 'You paused it.' }, change)
  expect(host.textContent).toContain('You paused it.')
  expect(button('Pause')).toBeNull()
  await press('Resume')
  expect(change).toHaveBeenCalledWith('resume')
  await show({ status: 'met' }, change)
  expect([button('Pause'), button('Resume')]).toEqual([null, null])
  expect(button('Clear')).not.toBeNull()
})

it('offers nothing where this page cannot write', async () => {
  await show({})
  expect(button('Clear')).toBeNull()
})
