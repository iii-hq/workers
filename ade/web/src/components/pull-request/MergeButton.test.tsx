// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { MergeButton } from './MergeButton'
import { SOONEST_MS } from './use-second-click'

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
/** Once the words can have been read. */
const click = () =>
  act(async () => {
    vi.advanceTimersByTime(SOONEST_MS)
    button().click()
  })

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
  expect(label()).toBe('Squash aaaaaaa into main?')
  expect(onConfirm).not.toHaveBeenCalled()
  await click()
  expect(onConfirm).toHaveBeenCalledTimes(1)
  expect(label()).toBe('Squash and merge')
})

it('takes a double click and a key held down for one', async () => {
  await show()
  const twice = (detail: number) =>
    act(async () => {
      button().dispatchEvent(new MouseEvent('click', { bubbles: true, detail }))
    })
  await twice(1)
  await twice(2)
  // Two quick presses of a key: a click without a count.
  await twice(0)
  expect(onConfirm).not.toHaveBeenCalled()
  const held = new KeyboardEvent('keydown', {
    key: 'Enter',
    repeat: true,
    bubbles: true,
    cancelable: true,
  })
  await act(async () => {
    button().dispatchEvent(held)
  })
  // The browser clicks for it otherwise.
  expect(held.defaultPrevented).toBe(true)
  expect(document.querySelector('[role=status]')?.textContent).toContain(
    'Press again',
  )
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
    { also: 'Delete the branch' },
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
  // It keeps the focus, and takes no click.
  expect(button().getAttribute('aria-disabled')).toBe('true')
  await click()
  expect(onConfirm).not.toHaveBeenCalled()
  expect(label()).toBe('Merging…')
})

it('says what goes in where, before the first click and while it asks', async () => {
  await show()
  const heard = () => button().getAttribute('aria-description')
  const all = 'Squash and merge: harbor/ferry#12, commit aaaaaaa into main.'
  expect(heard()).toBe(all)
  await click()
  expect(heard()).toBe(all)
  await show({ also: 'Delete the branch winter' })
  expect(heard()).toContain('It also does this: Delete the branch winter.')
  await show({ does: 'turn-on-auto-merge' })
  expect(heard()).toContain('What is pushed until then goes in too.')
})

it('only joins the queue where the branch has one', async () => {
  await show({ queues: true })
  expect(label()).toBe('Add to the merge queue')
  await click()
  expect(label()).toBe('Add aaaaaaa to the merge queue of main?')
  await show({ queues: true, does: 'turn-on-auto-merge' })
  expect(button().getAttribute('aria-description')).toContain(
    'It joins the merge queue by itself',
  )
  await click()
  expect(label()).toBe('Auto-queue, later pushes too, for main?')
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
  expect(label()).toBe('Auto-squash, later pushes too, into main?')
  await click()
  expect(onConfirm).toHaveBeenCalledTimes(1)
})
