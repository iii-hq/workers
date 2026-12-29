// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { type FunctionEntry, STATIC_FUNCTIONS } from '@/lib/functions'
import {
  loadFunctionsCatalog,
  useFunctionsCatalog,
} from './use-functions-catalog'

const fetchFunctionsCatalog = vi.hoisted(() => vi.fn())
vi.mock('@/lib/functions-catalog', () => ({ fetchFunctionsCatalog }))
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

/** Mounts the hook and says what it answers now. */
function mount(backendId: string): () => FunctionEntry[] {
  let entries: FunctionEntry[] = []
  function Probe() {
    entries = useFunctionsCatalog(backendId).functionEntries
    return null
  }
  act(() => createRoot(document.createElement('div')).render(<Probe />))
  return () => entries
}

it('reads nothing until somebody opens the list', async () => {
  const playground = mount('mock')
  await loadFunctionsCatalog()
  expect(fetchFunctionsCatalog).not.toHaveBeenCalled()
  expect(playground()).toBe(STATIC_FUNCTIONS)

  const chat = mount('real')
  expect(chat()).toEqual([])
  expect(fetchFunctionsCatalog).not.toHaveBeenCalled()

  const rows = () => [{ id: 'a::b', description: 'does b' }]
  fetchFunctionsCatalog.mockImplementation(async () => rows())
  await act(loadFunctionsCatalog)
  const first = chat()
  expect(first).toEqual(rows())
  // Nothing changed: nothing to draw again.
  await act(loadFunctionsCatalog)
  expect(chat()).toBe(first)

  fetchFunctionsCatalog.mockRejectedValue(new Error('down'))
  await act(loadFunctionsCatalog)
  expect(chat()).toBe(first)
})
