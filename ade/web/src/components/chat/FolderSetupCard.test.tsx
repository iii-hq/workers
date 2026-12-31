// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { type FolderSetup, parseFolderSetup } from '@/lib/folder-setup'
import { FolderSetupCard } from './FolderSetupCard'

let root: Root
let host: HTMLDivElement
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.createElement('div')
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})
const wire = {
  id: 'a',
  revision: 3,
  phase: 'running',
  started_at_ms: 1_000,
  branch: 'chat-1',
  steps: [
    {
      id: 'fetch',
      label: 'Fetch base branch',
      status: 'warning',
      started_at_ms: 1_000,
      ended_at_ms: 3_000,
      detail: 'not the newest',
    },
    { id: 'new', label: 'One no page knows', status: 'running', percent: 43.7 },
    { id: 'odd', label: 'Unknown state', status: 'dancing' },
  ],
}
const setup = parseFolderSetup(wire) as FolderSetup
const act3 = { onCancel: vi.fn(), onWorkLocally: vi.fn(), onTryAgain: vi.fn() }
const show = (over: Partial<FolderSetup> = {}) =>
  act(async () =>
    root.render(<FolderSetupCard setup={{ ...setup, ...over }} {...act3} />),
  )
const buttons = () =>
  [...host.querySelectorAll('button')].map((one) => one.textContent)
const rows = () =>
  [...host.querySelectorAll('li')].map((li) => li.getAttribute('aria-label'))

it('takes nothing from a worker that says nothing usable', () => {
  expect(parseFolderSetup(null)).toBeNull()
  expect(parseFolderSetup({ ...wire, phase: 'elsewhere' })).toBeNull()
})

it('shows the steps the worker names, and what can be done meanwhile', async () => {
  await show()
  expect(host.querySelector('[role=status]')?.textContent).toBe(
    'Setting up worktree…',
  )
  expect(rows()).toEqual([
    'Fetch base branch, done, with a remark, not the newest',
    'One no page knows, running, 43%',
  ])
  expect(buttons()).toEqual(['Details', 'Work locally', 'Cancel'])
})

it('says why it failed, and lets the person choose', async () => {
  await show({ phase: 'failed', endedAt: 5_000, error: 'disk full' })
  expect(host.textContent).toContain('disk full')
  expect(buttons()).toEqual(['Details', 'Try again', 'Work locally', 'Cancel'])
  for (const button of [...host.querySelectorAll('button')].slice(1))
    await act(async () => button.click())
  for (const done of Object.values(act3)) expect(done).toHaveBeenCalledOnce()
})

it('is one line when it is done, with its steps behind "Details"', async () => {
  await show({ phase: 'done', endedAt: 5_000 })
  expect(rows()).toEqual([])
  expect(buttons()).toEqual(['Details'])
  await act(async () => host.querySelector('button')?.click())
  expect(rows()).toHaveLength(2)
  expect(host.textContent).toContain('chat-1')
})
