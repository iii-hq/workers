// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { useCatalog } from './agent-fields'

// The console brings it along, and the hook draws nothing of it.
vi.mock('@iii-dev/console-ui', () => ({}))

it('reads a list again after its event, and a refused one when the person comes back', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const node = document.createElement('div')
  const root = createRoot(node)
  const handlers = new Map<string, () => void>()
  const observed = new Map<string, string>()
  const host = {
    iii: {
      browserId: 'test',
      on: (id: string, handler: () => void) => {
        handlers.set(`${id}::test`, handler)
        return () => handlers.delete(`${id}::test`)
      },
      observe: (source: string, target: string) => {
        observed.set(source, target)
        return () => observed.delete(source)
      },
    },
  } as unknown as Host
  let read = async () => ['one']
  const fetch = () => read()
  const Picker = () => {
    const { items, error } = useCatalog(host, 'things', ['things::on-changed'], fetch)
    return error ? 'refused' : (items?.join() ?? 'loading')
  }
  const event = () => act(async () => handlers.get(observed.get('things::on-changed')!)!())
  try {
    await act(async () => root.render(<Picker />))
    expect(node.textContent).toBe('one')
    read = async () => ['one', 'two']
    await event()
    expect(node.textContent).toBe('one,two')
    read = async () => {
      throw new Error('not allowed')
    }
    await event()
    expect(node.textContent).toBe('refused')
    read = async () => ['three']
    await act(async () => void window.dispatchEvent(new Event('focus')))
    expect(node.textContent).toBe('three')
  } finally {
    await act(async () => root.unmount())
    vi.unstubAllGlobals()
  }
  expect(observed.size).toBe(0)
})
