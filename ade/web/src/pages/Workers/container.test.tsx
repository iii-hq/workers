// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { notConnectedError, setConnectionGone } from '@/lib/engine-return'
import { LogTab } from './container'

it('follows from the same cursor after an offline timeout but reports an online timeout', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.createElement('div')
  const root = createRoot(host)
  const cursor = { offset: 42 }
  let expire!: () => void
  const logs = vi
    .fn()
    .mockResolvedValueOnce({
      containers: [{ container: 'a', cursor, entries: [] }],
    })
    .mockReturnValueOnce(
      new Promise((_, reject) => {
        expire = () => reject({ code: 'TIMEOUT' })
      }),
    )
    .mockRejectedValueOnce(notConnectedError())
    .mockRejectedValueOnce({ code: 'TIMEOUT' })
  try {
    await act(async () =>
      root.render(
        <TooltipProvider>
          <LogTab api={{ logs } as never} name="a" />
        </TooltipProvider>,
      ),
    )
    expect(logs).toHaveBeenCalledTimes(2)
    setConnectionGone(true)
    await act(async () => expire())
    expect(host.textContent).not.toContain('The log is unavailable')
    await act(async () => setConnectionGone(false))
    expect(logs).toHaveBeenCalledTimes(4)
    expect(logs.mock.calls[3]).toEqual(logs.mock.calls[1])
    expect(host.textContent).toContain('The log is unavailable')
  } finally {
    act(() => root.unmount())
    setConnectionGone(false)
    vi.unstubAllGlobals()
  }
})
