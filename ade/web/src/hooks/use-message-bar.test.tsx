// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  isInBar,
  parseMessageBar,
  rememberMessageBar,
  useMessageBar,
} from '@/lib/message-bar'
import { subscribeObserved } from '@/lib/observe-events'
import { MessageBarSync, setInBar } from './use-message-bar'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/observe-events', () => ({ subscribeObserved: vi.fn() }))

const id = 'console-message-bar'
let remote: { value: unknown; metadata: unknown; away: boolean }
/** What the engine calls when the entry changed. */
let changed = () => {}
let connected = (_state: string) => {}

function Out() {
  const bar = useMessageBar()
  return (
    <output>
      {['memory', 'agent', 'judge-provider']
        .filter((button) => !isInBar(bar, button))
        .join(' ')}
    </output>
  )
}
const out = () => document.querySelector('output')?.textContent
const settle = () =>
  act(async () => {
    await new Promise((done) => setTimeout(done, 0))
  })
async function open() {
  const root = createRoot(
    document.body.appendChild(document.createElement('div')),
  )
  await act(async () =>
    root.render(
      <>
        <MessageBarSync />
        <Out />
      </>,
    ),
  )
  await settle()
  return () => act(async () => root.unmount())
}
/** The choice, whether or not the engine takes it. */
const choose = (button: string, inBar: boolean) =>
  act(async () => {
    await setInBar(button, inBar).catch(() => undefined)
  })

beforeEach(() => {
  document.body.innerHTML = ''
  localStorage.clear()
  rememberMessageBar({}, {})
  remote = {
    value: null,
    metadata: { iii_console: 'message-bar' },
    away: false,
  }
  vi.mocked(subscribeObserved).mockImplementation(async (_, __, onEvent) => {
    changed = () => onEvent({} as never)
    return () => {}
  })
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      connected = listener
      return () => {}
    },
    call: async (fn: string, payload: { value: unknown }) => {
      if (remote.away) throw new Error('offline')
      if (fn === 'configuration::schema')
        return { id, metadata: remote.metadata }
      if (fn === 'configuration::set') remote.value = payload.value
      return { value: remote.value }
    },
  } as never)
})

it('has every button in the box until one is taken out, on every device', async () => {
  const close = await open()
  expect(out()).toBe('')
  await choose('agent', false)
  expect(out()).toBe('agent')
  expect(remote.value).toEqual({ agent: false })
  // Another device brings it back and takes another one out.
  remote.value = { agent: true, memory: false }
  await act(async () => changed())
  await settle()
  expect(out()).toBe('memory')
  await close()
})

it("keeps another device's change to another button", async () => {
  const close = await open()
  remote.value = { memory: false }
  await choose('agent', false)
  expect(remote.value).toEqual({ memory: false, agent: false })
  expect(out()).toBe('memory agent')
  await close()
})

it('gives the engine what was changed while it was away', async () => {
  const close = await open()
  remote.away = true
  await choose('agent', false)
  await choose('judge-provider', false)
  expect(out()).toBe('agent judge-provider')
  remote = { ...remote, away: false, value: { memory: false } }
  await act(async () => connected('connected'))
  await settle()
  expect(remote.value).toEqual({
    memory: false,
    agent: false,
    'judge-provider': false,
  })
  await close()
})

it("leaves another worker's entry of that name alone", async () => {
  remote = { ...remote, metadata: null, value: { agent: false } }
  const close = await open()
  await choose('memory', false)
  expect(remote.value).toEqual({ agent: false })
  expect(out()).toBe('memory')
  await close()
})

it.each([null, 'agent', 7, ['agent'], undefined])(
  'takes %j as nothing chosen',
  (value) => expect(parseMessageBar(value)).toEqual({}),
)

it('takes only a yes or no for a button', () => {
  expect(
    parseMessageBar({ agent: false, memory: 'no', '<b>': false, a: null }),
  ).toEqual({ agent: false })
})
