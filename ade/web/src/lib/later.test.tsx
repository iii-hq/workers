// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { later } from './later'

const Page = ({ name }: { name: string }) => <p>{name}</p>
let host: HTMLDivElement
let root: Root

beforeEach(() => {
  ;(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true
  host = document.createElement('div')
  root = createRoot(host)
})
afterEach(async () => act(async () => root.unmount()))

describe('later', () => {
  it('reads the page when it is rendered, once, then shows it at once', async () => {
    const load = vi.fn(async () => Page)
    const View = later(load)
    await act(async () => root.render(<View name="workers" />))
    expect(host.textContent).toBe('workers')
    act(() => root.render(<View key="again" name="again" />))
    expect(host.textContent).toBe('again')
    expect(load).toHaveBeenCalledTimes(1)
  })

  it('tries again when a read failed', async () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {})
    const load = vi
      .fn(async () => Page)
      .mockRejectedValueOnce(new Error('offline'))
    const View = later(load)
    await act(async () => root.render(<View name="workers" />))
    expect(host.textContent).toBe('')
    await act(async () => root.render(<View key="again" name="workers" />))
    expect(host.textContent).toBe('workers')
    quiet.mockRestore()
  })
})
