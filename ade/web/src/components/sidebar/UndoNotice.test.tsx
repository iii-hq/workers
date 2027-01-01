// @vitest-environment jsdom
import { Activity, act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { offerUndo, UNDO_MS } from '@/lib/undo-offers'
import { UndoNotice } from './UndoNotice'

let container: HTMLDivElement
let root: Root
const show = (mode: 'visible' | 'hidden') =>
  act(async () =>
    root.render(
      <Activity mode={mode}>
        <UndoNotice />
      </Activity>,
    ),
  )
const frame = () =>
  act(async () => {
    vi.advanceTimersToNextFrame()
  })
const archive = () =>
  act(async () =>
    offerUndo({
      kind: 'archive',
      summary: () => 'Chat archived',
      undo: () => {},
      focus: true,
    }),
  )

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.advanceTimersByTime(UNDO_MS)
  container.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('takes the focus once, not again when its list comes back', async () => {
  await show('visible')
  await archive()
  await frame()
  const undo = container.querySelector('button')
  expect(document.activeElement).toBe(undo)
  undo?.blur()

  await show('hidden')
  await show('visible')
  await frame()
  expect(container.querySelector('button')).not.toBeNull()
  expect(document.activeElement).toBe(document.body)

  await archive()
  await frame()
  expect(document.activeElement).toBe(container.querySelector('button'))
})

it('leaves the focus alone in another list that opens with it there', async () => {
  await show('visible')
  await archive()
  await frame()
  container.querySelector('button')?.blur()
  await show('hidden')

  const other = document.body.appendChild(document.createElement('div'))
  const second = createRoot(other)
  await act(async () => second.render(<UndoNotice />))
  await frame()
  expect(other.querySelector('button')).not.toBeNull()
  expect(document.activeElement).toBe(document.body)
  await act(async () => second.unmount())
  other.remove()
})
