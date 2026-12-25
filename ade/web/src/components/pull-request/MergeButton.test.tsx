// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { MergeButton } from './MergeButton'

const onConfirm = vi.fn()
let root: Root
const show = (more: Partial<ComponentProps<typeof MergeButton>> = {}) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <MergeButton
          does="merge"
          name="harbor/ferry#12"
          commit="aaaaaaaaaa"
          base="main"
          method="squash"
          provider="github"
          onConfirm={onConfirm}
          {...more}
        />
      </TooltipProvider>,
    ),
  )
const button = () => document.querySelector('button') as HTMLButtonElement
const label = () => button().getAttribute('aria-label')
const click = () => act(async () => button().click())

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  onConfirm.mockReset()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('merges with the second click only', async () => {
  await show()
  expect(label()).toBe('Squash and merge')
  await click()
  expect(label()).toBe('Merge aaaaaaa into main?')
  expect(onConfirm).not.toHaveBeenCalled()
  await click()
  expect(onConfirm).toHaveBeenCalledTimes(1)
  expect(label()).toBe('Squash and merge')
})

it.each([
  ['three seconds', () => vi.advanceTimersByTime(3_000)],
  [
    'Escape',
    () => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })),
  ],
  [
    'a press elsewhere',
    () => document.body.dispatchEvent(new Event('pointerdown')),
  ],
  ['another window', () => window.dispatchEvent(new Event('blur'))],
])('takes the first click back after %s', async (_, happens) => {
  await show()
  await click()
  await act(async () => {
    happens()
  })
  expect(label()).toBe('Squash and merge')
  await click()
  expect(onConfirm).not.toHaveBeenCalled()
})

it('starts anew when another commit, branch or method stands there', async () => {
  for (const other of [
    { commit: 'bbbbbbbbbb' },
    { base: 'next' },
    { method: 'merge' },
  ]) {
    await show()
    await click()
    await show(other)
    await click()
    expect(onConfirm).not.toHaveBeenCalled()
    await act(async () => vi.advanceTimersByTime(3_000))
  }
})

it('does nothing while it can’t be done, and says why', async () => {
  await show({ why: 'A review is missing.' })
  expect(button().getAttribute('aria-description')).toBe('A review is missing.')
  await click()
  await click()
  expect(onConfirm).not.toHaveBeenCalled()
  await show({ sending: true })
  expect(button().disabled).toBe(true)
  expect(label()).toBe('Merging…')
})

it('leaves the question to a dialog where there is one', async () => {
  await show({ isAskedElsewhere: true })
  await click()
  expect(onConfirm).toHaveBeenCalledTimes(1)
})

it('turns auto-merge on the same way', async () => {
  await show({ does: 'turn-on-auto-merge' })
  expect(label()).toBe('Auto-merge (squash and merge)')
  await click()
  expect(label()).toBe('Auto-merge aaaaaaa into main?')
  await click()
  expect(onConfirm).toHaveBeenCalledTimes(1)
})
