// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { subscribeObserved } from '@/lib/observe-events'
import { EffortDisplayRow } from '@/pages/Configuration/tabs/EffortDisplayRow'
import * as api from '@/pages/Configuration/tabs/WorkersTab/api'
import { chooseEffortDisplay, EffortDisplaySync } from './use-effort-display'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ addConnectionStateListener: vi.fn() }),
}))
vi.mock('@/lib/observe-events', () => ({ subscribeObserved: vi.fn() }))

const id = 'console-effort-display'
let changed: () => void
let close: () => Promise<void>

beforeEach(async () => {
  vi.mocked(subscribeObserved).mockImplementation(async (_, __, onEvent) => {
    changed = () => onEvent({} as never)
    return () => {}
  })
  vi.spyOn(api, 'getConfigurationSchema').mockResolvedValue({
    id,
    metadata: { iii_console: 'effort-display' },
  } as never)
  vi.spyOn(api, 'getConfiguration').mockResolvedValue(null)
  vi.spyOn(api, 'setConfiguration').mockResolvedValue({} as never)
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  close = async () => {
    await act(async () => root.unmount())
    host.remove()
  }
  await act(async () =>
    root.render(
      <>
        <EffortDisplaySync />
        <ul>
          <EffortDisplayRow />
        </ul>
      </>,
    ),
  )
})

afterEach(async () => {
  await close()
  vi.restoreAllMocks()
})

it('follows the effort display chosen in another browser', async () => {
  // The select draws its arrow as text behind the word.
  const shown = () =>
    document.querySelector('[aria-label="Effort display"]')?.textContent
  expect(shown()).toContain('Word')
  vi.mocked(api.getConfiguration).mockResolvedValue('bars')
  await act(async () => changed())
  expect(shown()).toContain('Bars')
  expect(api.setConfiguration).not.toHaveBeenCalled()
})

it('reports a failed save until the engine accepts the choice', async () => {
  vi.mocked(api.setConfiguration).mockRejectedValueOnce(new Error('offline'))
  await act(async () => chooseEffortDisplay('bars'))
  expect(document.querySelector('[role="alert"]')?.textContent).toBe(
    'Not saved on the engine',
  )
  await act(async () => changed())
  expect(api.setConfiguration).toHaveBeenLastCalledWith({ id, value: 'bars' })
  expect(document.querySelector('[role="alert"]')).toBeNull()
})

it('the next page starts with what the engine said last', async () => {
  const first = async () => {
    vi.resetModules()
    const { useEffortDisplay } = await import('./use-effort-display')
    let display = ''
    const Probe = () => {
      display = useEffortDisplay().display
      return null
    }
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<Probe />))
    await act(async () => root.unmount())
    return display
  }
  vi.mocked(api.getConfiguration).mockResolvedValue('bars')
  await act(async () => changed())
  expect(await first()).toBe('bars')
  vi.mocked(api.getConfiguration).mockResolvedValue(null)
  await act(async () => changed())
  expect(await first()).toBe('word')
})
