// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { type FunctionEntry, STATIC_FUNCTIONS } from '@/lib/functions'
import {
  loadFunctionsCatalog,
  useFunctionsCatalog,
  useFunctionsLoading,
} from './use-functions-catalog'

const fetchFunctionsCatalog = vi.hoisted(() => vi.fn())
vi.mock('@/lib/functions-catalog', () => ({ fetchFunctionsCatalog }))
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let isLoading = false

/** Mounts the hook and says what it answers now. */
function mount(backendId: string): () => FunctionEntry[] {
  let entries: FunctionEntry[] = []
  function Probe() {
    entries = useFunctionsCatalog(backendId).functionEntries
    isLoading = useFunctionsLoading()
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

  let answer = (_rows: FunctionEntry[]) => {}
  fetchFunctionsCatalog.mockReturnValueOnce(
    new Promise<FunctionEntry[]>((resolve) => {
      answer = resolve
    }),
  )
  let reading = Promise.resolve()
  act(() => {
    reading = loadFunctionsCatalog()
  })
  expect(isLoading).toBe(true)
  await act(async () => {
    answer([])
    await reading
  })
  expect(isLoading).toBe(false)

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
