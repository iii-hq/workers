// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { tellListFailure, useListFailure } from '@/lib/list-failure'
import type { RemovalPreview } from '@/lib/sessions/removal-preview'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  preview: vi.fn<(c: Conversation) => Promise<RemovalPreview>>(),
}))
vi.mock('@/lib/sessions/removal-preview', () => ({
  getRemovalPreview: mocks.preview,
}))

import { useRemoveSeveral } from './use-remove-several'

const chat = (id: string): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
})
const remove = vi.fn(async (_id: string) => {})
let root: Root
let host: HTMLElement
let several: ReturnType<typeof useRemoveSeveral>
let failure: string | null
function Probe() {
  failure = useListFailure()
  several = useRemoveSeveral({ chats: ['a', 'b', 'c'].map(chat), remove })
  return several.dialog
}
const question = () => document.querySelector('[role="alertdialog"]')
const press = (label: string) =>
  act(async () =>
    [...(question()?.querySelectorAll('button') ?? [])]
      .find((b) => b.textContent?.startsWith(label))
      ?.click(),
  )

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  mocks.preview.mockImplementation(async ({ id, title }) => ({
    id,
    title,
    hasChildren: false,
    hasRunningWork: id === 'b',
    empty: false,
  }))
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  await act(async () => root.render(<Probe />))
})
afterEach(async () => {
  await act(async () => {
    root.unmount()
    tellListFailure(null)
  })
  host.remove()
  vi.unstubAllGlobals()
})

it('asks once for all of them, and names the one at work', async () => {
  await act(async () => several.ask(['a', 'b']))
  expect(question()?.textContent).toContain('Delete 2 chats?')
  expect(question()?.textContent).toContain('“b” still works')
  expect(remove).not.toHaveBeenCalled()
  await press('Stop and delete')
  expect(remove.mock.calls).toEqual([['a'], ['b']])
  expect(question()).toBeNull()
})

it('keeps asking for the one that could not be deleted', async () => {
  remove.mockImplementationOnce(async () => {
    throw new Error('offline')
  })
  await act(async () => several.ask(['a', 'c']))
  await press('Delete')
  expect(question()?.textContent).toContain('Not deleted: “a” (offline)')
  expect(question()?.textContent).toContain('Delete chat?')
  await press('Retry')
  expect(remove.mock.calls).toEqual([['a'], ['c'], ['a']])
})

it('deletes nothing when one could not be looked at', async () => {
  mocks.preview.mockRejectedValueOnce(new Error('no answer'))
  await act(async () => several.ask(['a', 'b']))
  expect(question()).toBeNull()
  expect(failure).toBe('The chats were not deleted: no answer')
})
