// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { fetchSharedFolders } from '@/lib/working-dir'
import { useSharedFolders } from './use-shared-folders'

vi.mock('@/lib/working-dir', () => ({ fetchSharedFolders: vi.fn() }))

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('asks again until the harness has said, and not after it left', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  const ask = vi
    .mocked(fetchSharedFolders)
    .mockRejectedValueOnce(new Error('away'))
    .mockResolvedValueOnce([])
  const seen: (readonly string[] | null)[] = []
  function Probe({ enabled }: { enabled: boolean }) {
    seen.push(useSharedFolders(enabled))
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe enabled={false} />))
  expect(ask).not.toHaveBeenCalled()
  await act(async () => root.render(<Probe enabled />))
  expect(seen.at(-1)).toBeNull()
  await act(() => vi.advanceTimersByTimeAsync(5_000))
  expect(seen.at(-1)).toEqual([])
  await act(() => vi.advanceTimersByTimeAsync(20_000))
  expect(ask).toHaveBeenCalledTimes(2)

  ask.mockRejectedValue(new Error('away'))
  await act(async () => root.render(<Probe key="again" enabled />))
  await act(async () => root.unmount())
  await act(() => vi.advanceTimersByTimeAsync(20_000))
  expect(ask).toHaveBeenCalledTimes(3)
})
