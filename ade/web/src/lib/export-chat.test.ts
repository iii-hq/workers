// @vitest-environment jsdom
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const mockCall = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mockCall }),
}))

import type { Conversation } from '@/types/chat'
import { exportChat, useExportNotice } from './export-chat'
import {
  registerExtObserverActivityRenderer,
  registerExtRenderer,
  setUiAssetsStatus,
  setWorkerPagesOff,
  setWorkerScriptFailed,
} from './ui-slots'

const chat: Conversation = {
  id: 's-1',
  title: 'Chat',
  model: null,
  messages: [],
  hydrated: false,
  createdAt: 1,
  updatedAt: 1,
}
const call = (id: string, functionId: string, args: unknown) => ({
  entry_id: `e_${id}`,
  message: {
    role: 'assistant',
    content: [
      { type: 'function_call', id, function_id: functionId, arguments: args },
    ],
    timestamp: 1,
  },
})
const result = (id: string, text: string) => ({
  entry_id: `e_${id}_result`,
  message: {
    role: 'function_result',
    function_call_id: id,
    function_id: '',
    content: [{ type: 'text', text }],
    details: null,
    is_error: false,
    timestamp: 1,
  },
})
const login = [call('c1', 'cloud::login', { token: 'TOPSECRET' })]

let offs: (() => void)[] = []
let copied: string[]
let takes: boolean

/** As a worker's page does it: everything of its functions is hidden. */
const hideCalls = (functionId: string) =>
  offs.push(
    registerExtRenderer({
      scope: 'cloud',
      path: 'cloud/page.js',
      renderer: {
        id: 'cloud',
        isMatch: (id) => id === functionId,
        tryRender: () => null,
        redactRaw: () => '[hidden]',
      },
    }),
  )
const hideEvents = () =>
  offs.push(
    registerExtObserverActivityRenderer({
      scope: 'mail',
      path: 'mail/page.js',
      renderer: {
        id: 'mail',
        isMatch: (id) => id === 'mail::on-new',
        tryRender: () => null,
        redactRaw: () => '[hidden]',
      },
    }),
  )
const reads = () =>
  mockCall.mock.calls.filter(([id]) => id === 'session::messages').length
const store = (messages: unknown[]) =>
  mockCall.mockImplementation(async (id: string) =>
    id === 'session::messages'
      ? { messages, next_cursor: null }
      : { workers: [] },
  )

/** What the page says about the last export. */
const noticeShown = () => {
  const host = document.createElement('div')
  const root = createRoot(host)
  const Notice = () => useExportNotice()?.text
  act(() => root.render(createElement(Notice)))
  const { textContent } = host
  act(() => root.unmount())
  return textContent
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  setUiAssetsStatus('ready')
  copied = []
  takes = true
  vi.stubGlobal('ClipboardItem', undefined)
  vi.stubGlobal('navigator', {
    clipboard: {
      writeText: async (text: string) => {
        if (!takes) throw new Error('no click')
        copied.push(text)
      },
    },
  })
  vi.spyOn(console, 'error').mockImplementation(() => {})
})
afterEach(() => {
  for (const off of offs) off()
  offs = []
  setUiAssetsStatus('unavailable')
  setWorkerPagesOff(false)
  setWorkerScriptFailed('cloud/page.js', false)
  mockCall.mockReset()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('keeps out what a worker keeps out of its calls, also when its page loads late', async () => {
  store(login)
  setUiAssetsStatus('loading')
  const done = exportChat('copy', chat)
  await new Promise((resolve) => setTimeout(resolve, 20))
  expect(copied).toEqual([])
  hideCalls('cloud::login')
  setUiAssetsStatus('ready')
  await done
  expect(copied).toHaveLength(1)
  expect(copied[0]).toContain('[hidden]')
  expect(copied[0]).not.toContain('TOPSECRET')
})

it('says that nothing is held back where worker pages are off', async () => {
  store(login)
  setWorkerPagesOff(true)
  await exportChat('copy', chat)
  expect(copied[0]).toContain('TOPSECRET')
  expect(noticeShown()).toMatch(/^Chat copied\. Worker pages are off/)
})

it.each([
  ['copy', 'did not come'],
  ['copy', 'are late'],
  ['download', 'did not come'],
  ['download-with-subagents', 'did not come'],
] as const)('refuses to %s where the pages %s', async (what, how) => {
  store(login)
  setUiAssetsStatus(how === 'are late' ? 'loading' : 'unavailable')
  const done = exportChat(what, chat)
  setUiAssetsStatus('unavailable')
  await done
  expect(copied).toEqual([])
  expect(reads()).toBe(0)
  expect(noticeShown()).toMatch(/^Nothing was exported: .* try again\.$/)
  // They came after all.
  setUiAssetsStatus('ready')
  await exportChat('copy', chat)
  expect(noticeShown()).toBe('Chat copied.')
})

it('names a worker whose page did not load, also when the browser refused first', async () => {
  store(login)
  setWorkerScriptFailed('cloud/page.js', true)
  takes = false
  await exportChat('copy', chat)
  takes = true
  await exportChat('copy', chat)
  expect(reads()).toBe(1)
  expect(copied).toHaveLength(1)
  expect(noticeShown()).toContain('Chat copied. The page of cloud didn’t load')
  // Nobody knows what that page would have hidden.
  expect(copied[0]).toContain('cloud::login')
  expect(copied[0]).not.toContain('TOPSECRET')
})

it('keeps what the pages that are there have a word in', async () => {
  const event = (text: string) => ({
    entry_id: 'e_fire_o1_1',
    message: { role: 'user', content: [{ type: 'text', text }], timestamp: 2 },
  })
  store([
    ...login,
    call('c2', 'mail::send', { subject: 'Lunch' }),
    call('c3', 'harness::observe', { function_id: 'cloud::on-login' }),
    result('c3', JSON.stringify({ observer_id: 'o1' })),
    event('[notification] cloud: {"token":"TOPSECRET"}'),
  ])
  offs.push(
    registerExtRenderer({
      scope: 'mail',
      path: 'mail/page.js',
      renderer: {
        id: 'mail',
        isMatch: (id) => id.startsWith('mail::'),
        tryRender: () => null,
      },
    }),
  )
  setWorkerScriptFailed('cloud/page.js', true)
  await exportChat('copy', chat)
  expect(copied[0]).toContain('Lunch')
  expect(copied[0]).toContain('[notification] cloud: (left out')
  expect(copied[0]).not.toContain('TOPSECRET')
})

it('writes a refused text anew once a worker says what to leave out', async () => {
  store(login)
  takes = false
  await exportChat('copy', chat)
  hideCalls('cloud::login')
  takes = true
  await exportChat('copy', chat)
  expect(reads()).toBe(2)
  expect(copied[0]).toContain('[hidden]')
  expect(copied[0]).not.toContain('TOPSECRET')
})

it.each([
  ['as JSON', 'mail: {"body":"TOPSECRET"}', 'mail: (left out'],
  ['as plain text', 'mail: TOPSECRET', '(left out'],
  ['cut off', 'mail: {"body":"TOPSECRET', '(left out'],
])(
  'leaves out an event, %s, while nothing says which observer it came from',
  async (_, event, shown) => {
    store([
      {
        entry_id: 'e_fire_o1_1',
        message: {
          role: 'user',
          content: [{ type: 'text', text: `[notification] ${event}` }],
          timestamp: 2,
        },
      },
    ])
    await exportChat('copy', chat)
    // No worker hides anything of an event: it is as the screen shows it.
    expect(copied[0]).toContain('TOPSECRET')
    hideEvents()
    await exportChat('copy', chat)
    expect(copied[1]).toContain(`[notification] ${shown}`)
    expect(copied[1]).not.toContain('TOPSECRET')
  },
)

it('goes on where the engine is set to serve no pages, and says so', async () => {
  store(login)
  setUiAssetsStatus('unavailable', { disabled: true })
  await exportChat('copy', chat)
  expect(copied).toHaveLength(1)
  expect(noticeShown()).toMatch(/^Chat copied\. Worker pages are off/)
})

it('keeps out what a worker keeps out of what its observers report', async () => {
  store([
    call('c1', 'harness::observe', { function_id: 'mail::on-new' }),
    result('c1', JSON.stringify({ observer_id: 'o1' })),
    {
      entry_id: 'e_fire_o1_1',
      message: {
        role: 'user',
        content: [
          { type: 'text', text: '[notification] mail: {"body":"TOPSECRET"}' },
        ],
        timestamp: 2,
      },
    },
  ])
  hideEvents()
  await exportChat('copy', chat)
  expect(copied[0]).toContain('[notification] mail: [hidden]')
  expect(copied[0]).not.toContain('TOPSECRET')
})

it('runs once, however often it is asked for meanwhile', async () => {
  store(login)
  await Promise.all([exportChat('copy', chat), exportChat('copy', chat)])
  expect(reads()).toBe(1)
  expect(copied).toHaveLength(1)
})

it('has the text ready for the next try when the browser refused it', async () => {
  store(login)
  takes = false
  await exportChat('copy', chat)
  takes = true
  await exportChat('copy', chat)
  expect(copied).toHaveLength(1)
  expect(reads()).toBe(1)
  // Copied once, it is read again.
  await exportChat('copy', chat)
  expect(reads()).toBe(2)
})
