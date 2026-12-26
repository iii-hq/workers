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

it.each([
  ['its component', () => <Card />],
  ['its function', () => <p>running for {minutes()}m</p>],
])("a worker's card that reads the time in %s moves on", (_, tryRender) => {
  off = registerExtRenderer({
    scope: 'cloud',
    path: 'cloud/page.js',
    renderer: {
      id: 'cloud/page.js#deploy',
      isMatch: (id) => id === 'cloud::deploy',
      tryRender,
    },
  })
  act(() =>
    root.render(
      <TooltipProvider>
        <FunctionCallCard message={call} defaultOpen />
      </TooltipProvider>,
    ),
  )
  expect(host.textContent).toContain('running for 0m')
  act(() => vi.advanceTimersByTime(3 * 60_000))
  expect(host.textContent).toContain('running for 3m')
})
