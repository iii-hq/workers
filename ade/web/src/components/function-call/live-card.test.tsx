// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { registerExtRenderer } from '@/lib/ui-slots'
import type { FunctionCallMessage } from '@/types/chat'
import { FunctionCallCard } from './FunctionCallCard'

const START = 1_790_000_000_000
const call: FunctionCallMessage = {
  id: 'c1',
  role: 'function-call',
  functionId: 'cloud::deploy',
  input: {},
  output: { ok: true },
  createdAt: START,
}
let host: HTMLDivElement
let root: Root
let off: () => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({ now: START })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  off()
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

/** As a released worker writes it: the time is read while drawing. */
const minutes = () => Math.floor((Date.now() - START) / 60_000)
function Card() {
  'use no memo' // a worker's page is not compiled, this file is
  return <p>running for {minutes()}m</p>
}

/** The card of `tryRender`, for a call that may have changed. */
const show = (message = call) =>
  act(() =>
    root.render(
      <TooltipProvider>
        <FunctionCallCard message={message} defaultOpen />
      </TooltipProvider>,
    ),
  )
const register = (tryRender: () => React.ReactNode) => {
  off = registerExtRenderer({
    scope: 'cloud',
    path: 'cloud/page.js',
    renderer: {
      id: 'cloud/page.js#deploy',
      isMatch: (id) => id === 'cloud::deploy',
      tryRender,
    },
  })
}

it.each([
  ['its component', () => <Card />],
  ['its function', () => <p>running for {minutes()}m</p>],
])("a worker's card that reads the time in %s moves on", (_, tryRender) => {
  register(tryRender)
  show()
  expect(host.textContent).toContain('running for 0m')
  act(() => vi.advanceTimersByTime(3 * 60_000))
  expect(host.textContent).toContain('running for 3m')
})

it('comes back with the next change after its function threw on the clock', () => {
  const logged = vi.spyOn(console, 'error').mockImplementation(() => {})
  let broken = false
  register(() => {
    if (broken) throw new Error('no time')
    return <p>running for {minutes()}m</p>
  })
  show()
  broken = true
  act(() => vi.advanceTimersByTime(60_000))
  expect(host.textContent).not.toContain('running for')
  expect(logged).toHaveBeenCalledWith(
    '[iii-ui] renderer cloud/page.js#deploy threw',
    expect.any(Error),
  )
  broken = false
  show({ ...call, output: { ok: false } })
  expect(host.textContent).toContain('running for 1m')
  logged.mockRestore()
})

it('keeps what it drew last when its function gives the card up', () => {
  register(() => (minutes() < 3 ? <p>running for {minutes()}m</p> : null))
  show()
  act(() => vi.advanceTimersByTime(2 * 60_000))
  act(() => vi.advanceTimersByTime(5 * 60_000))
  expect(host.textContent).toContain('running for 2m')
  // The host asks anew once the call changes: the next renderer has it.
  show({ ...call, output: { ok: false } })
  expect(host.textContent).not.toContain('running for')
})
