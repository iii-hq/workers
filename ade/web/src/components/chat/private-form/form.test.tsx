// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import * as forms from '@/lib/pasted-keys/private-form'
import { keepSecret, usePastedKeys } from '@/lib/pasted-keys/store'
import type { FunctionCallMessage } from '@/types/chat'
import { KeptKeys } from '../pasted-keys/KeptKeys'
import { privateFormRenderer as renderer } from '.'
import { ASK, CHANGED, DEFER, FILL, GET } from './model'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => client }))
const key = { id: 'key', label: 'Secret key', kind: 'secret' }
const waiting = {
  form_id: 'f1',
  session_id: 's1',
  name: 'quay',
  ref: 'secret://quay',
  for: 'payments',
  title: 'Connect Quay',
  why: 'to take payments',
  state: 'waiting',
  fields: [key],
  keep: 'once',
  keep_options: ['once'],
  commands: false,
  checks: false,
  kept: false,
  checked: false,
}
const row = {
  id: 'r1',
  role: 'function-call',
  functionId: ASK,
  createdAt: 1,
  sessionId: 's1',
  input: { title: 'Do not show', fields: [{ label: 'Do not show' }] },
  output: {
    content: [],
    details: {
      status: 'awaiting_answer',
      session_id: 's1',
      question_id: 'f1',
      form: { v: 1, form_id: 'f1', title: 'Do not show' },
    },
  },
} satisfies FunctionCallMessage & { sessionId: string }
const secret = 'example-only-9472'
const off = vi.fn()
let root: Root
let pane: HTMLDivElement
let view: unknown
let change: (event: unknown) => void
let connection: (state: string) => void
let answer: () => Promise<unknown>
const call = vi.fn(async (fn: string, _payload: unknown) =>
  fn === GET ? view : answer(),
)
const observe = vi.fn(() => off)
const client = {
  browserId: 'tab',
  call,
  observe,
  on: (_id: string, handler: typeof change) => {
    change = handler
    return off
  },
  addConnectionStateListener: (handler: typeof connection) => {
    connection = handler
    return off
  },
}
const password = () =>
  pane.querySelector<HTMLInputElement>('input[type=password]')
function input() {
  const node = password()
  if (!node) throw new Error('Missing password field')
  return node
}
function button(text: string) {
  const node = [...pane.querySelectorAll('button')].find(
    (item) => item.textContent === text,
  )
  if (!node) throw new Error(`Missing button: ${text}`)
  return node
}
const mount = async () => {
  await act(async () => root.render(renderer.tryRender(row)))
}
async function type(value: string, node = input()) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(node, value)
    node.dispatchEvent(new Event('input', { bubbles: true }))
  })
}
async function press(text: string) {
  const trust = vi.spyOn(forms, 'trustedPress').mockReturnValue(true)
  try {
    await act(async () => button(text).click())
  } finally {
    trust.mockRestore()
  }
}

beforeEach(() => {
  vi.clearAllMocks()
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener() {},
    removeEventListener() {},
  }))
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  view = waiting
  answer = async () => {
    view = {
      ...waiting,
      state: 'filled',
      kept: true,
      told: 'The key is there.',
    }
    return { state: 'filled' }
  }
  pane = document.createElement('div')
  pane.dataset.chatSessionId = 's1'
  document.body.append(pane)
  root = createRoot(pane)
})

afterEach(() => {
  act(() => root.unmount())
  pane.remove()
  vi.unstubAllGlobals()
})

describe('private form', () => {
  it('takes only the id from an accepted result and draws only get', async () => {
    expect(renderer.isMatch(ASK)).toBe(true)
    expect(renderer.tryRender({ ...row, output: undefined })).toBeNull()
    expect(renderer.tryRender({ ...row, running: true })).toBeNull()
    expect(
      renderer.tryRender({ ...row, output: { ...row.output, error: {} } }),
    ).toBeNull()
    const copy = { ...row, sessionId: 'copy' }
    expect(renderer.tryRender(copy)).toBeNull()
    await mount()
    expect(call).toHaveBeenCalledWith(GET, { form_id: 'f1' }, expect.anything())
    expect(pane.textContent).toContain('Connect Quay')
    expect(pane.textContent).toContain(
      'Goes to payments, not into the chat. The agent asks for it “to take payments”',
    )
    expect(pane.textContent).not.toContain('Do not show')
    expect(pane.querySelector('select')).toBeNull()
    expect(button('Save').disabled).toBe(true)
  })

  it('refreshes only its own form, preserves typing and closes on reconnect', async () => {
    await mount()
    expect(observe).toHaveBeenCalledWith(
      { function_id: CHANGED, filters: { 'input.form_id': { $eq: 'f1' } } },
      expect.stringMatching(/::tab$/),
    )
    await type(secret)
    await act(async () => change({ form_id: 'other' }))
    expect(call).toHaveBeenCalledTimes(1)
    await act(async () => change({ form_id: 'f1', state: 'filled' }))
    expect(input().value).toBe(secret)
    expect(call).toHaveBeenCalledTimes(2)
    await act(async () => connection('disconnected'))
    expect(button('Save').disabled).toBe(true)
    view = { ...waiting, state: 'withdrawn' }
    await act(async () => connection('connected'))
    expect(password()).toBeNull()
    expect(pane.textContent).toContain('Withdrawn')
    act(() => root.render(null))
    expect(off).toHaveBeenCalledTimes(3)
  })

  it('keeps the form and what was typed when a read fails', async () => {
    await mount()
    await type(secret)
    call.mockRejectedValueOnce(new Error('gone for a moment'))
    await act(async () => change({ form_id: 'f1' }))
    expect(input().value).toBe(secret)
    expect(button('Save').disabled).toBe(false)
  })

  it('sends only fill on a real press, never on a scripted click, Enter or submit', async () => {
    await mount()
    await type(secret)
    expect(pane.innerHTML).not.toContain(secret)
    expect(button('Save').disabled).toBe(false)
    act(() => {
      button('Save').click()
      input().dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
      )
      input().form?.requestSubmit()
    })
    expect(call).toHaveBeenCalledTimes(1)
    await press('Save')
    expect(call.mock.calls.map(([fn]) => fn)).toEqual([GET, GET, FILL, GET])
    expect(call.mock.calls[2][1]).toEqual({
      form_id: 'f1',
      keep: 'once',
      values: { key: secret },
    })
    expect(password()).toBeNull()
    expect(pane.innerHTML).not.toContain(secret)
    expect(pane.textContent).toContain('The key is there.')
  })

  it.each([true, false])(
    'locks the form in flight and shows the refusal by its field (checks %s)',
    async (checks) => {
      view = { ...waiting, checks }
      let resolve!: (value: unknown) => void
      const pending = new Promise<unknown>((done) => {
        resolve = done
      })
      answer = () => pending
      await mount()
      await type(secret)
      await press('Save')
      expect(input().disabled).toBe(true)
      expect(pane.textContent).toContain(checks ? 'Checking…' : 'Sending…')
      const refused = {
        field: 'key',
        message: 'Quay refused it.',
        by_reader: checks,
      }
      await act(async () => resolve({ state: 'waiting', refused }))
      const alert = input().parentElement?.querySelector('[role=alert]')
      expect(alert?.textContent).toBe(
        checks ? 'payments says “Quay refused it.”' : 'Quay refused it.',
      )
      expect(input().value).toBe(secret)
      answer = async () => ({ state: 'waiting', refused: { message: secret } })
      await press('Save')
      expect(pane.innerHTML).not.toContain(secret)
    },
  )

  it('reads again after a lost reply without retrying or showing the error text', async () => {
    answer = async () => {
      throw new Error(secret)
    }
    await mount()
    await type(secret)
    await press('Save')
    expect(pane.textContent).toContain('No clear answer')
    expect(pane.innerHTML).not.toContain(secret)
    await act(async () => connection('connected'))
    expect(call.mock.calls.map(([fn]) => fn)).toEqual([
      GET,
      GET,
      FILL,
      GET,
      GET,
    ])
    expect(button('Save').disabled).toBe(false)
  })

  it.each([
    ['worker', { for: 'mail' }],
    ['name', { name: 'dock', ref: 'secret://dock' }],
    [
      'destination',
      {
        fields: [
          key,
          {
            id: 'host',
            label: 'Host',
            kind: 'text',
            destination: true,
            suggested: 'db.example',
          },
        ],
      },
    ],
    [
      'replacement',
      { replaces: { elsewhere: true, filled_at: '2026-01-01T10:00:00Z' } },
    ],
    ['label', { fields: [{ ...key, label: 'Another key' }] }],
    ['check', { checks: true }],
    ['duration', { keep_options: ['once', 'conversation'] }],
    ['commands', { commands: true }],
    [
      'worker connection',
      { newcomer: { known: true, connected_at: '2026-01-01T10:00:00Z' } },
    ],
    ['state', { state: 'not_now' }],
  ] as const)(
    'keeps the key and waits for another press after a change to %s',
    async (_, edit) => {
      await mount()
      await type(secret)
      view = { ...waiting, ...edit }
      await press('Save')
      expect(call.mock.calls.map(([fn]) => fn)).toEqual([GET, GET])
      expect(pane.textContent).toContain(
        'This form has changed. Look at it again before you save.',
      )
      expect(input().value).toBe(secret)
      expect(pane.innerHTML).not.toContain(secret)
      await type(`${secret}x`)
      await press('Save')
      expect(call.mock.calls.map(([fn]) => fn)).toEqual([
        GET,
        GET,
        GET,
        FILL,
        GET,
      ])
      expect(call.mock.calls[3][1]).toMatchObject({
        values: { key: `${secret}x` },
      })
    },
  )

  it('never moves a key into a text field that reused the id', async () => {
    await mount()
    await type(secret)
    view = { ...waiting, fields: [{ ...key, kind: 'text' }] }
    await press('Save')
    expect(pane.querySelector('input')?.value).toBe('')
    expect(button('Save').disabled).toBe(true)
    expect(call.mock.calls.map(([fn]) => fn)).toEqual([GET, GET])
  })

  it('keeps the key if the check before Save fails', async () => {
    await mount()
    await type(secret)
    call.mockRejectedValueOnce(new Error(secret))
    await press('Save')
    expect(pane.innerHTML).not.toContain(secret)
    expect(input().value).toBe(secret)
    expect(call.mock.calls.map(([fn]) => fn)).toEqual([GET, GET])
  })

  it('puts off without sending values, then lets the person return', async () => {
    answer = async () => {
      view = { ...waiting, state: 'not_now', told: 'The person put it off.' }
      return view
    }
    await mount()
    await type(secret)
    await press('Not now')
    expect(call.mock.calls[1].slice(0, 2)).toEqual([DEFER, { form_id: 'f1' }])
    expect(pane.textContent).toContain('The person put it off.')
    await press('Fill in')
    expect(input().value).toBe('')
  })

  it.each([
    [null, 'gone'],
    [{ ...waiting, state: 'refused' }, 'Not accepted'],
    [{ ...waiting, state: 'lapsed' }, 'reconnected'],
    [{ ...waiting, state: 'filled', gone_by: 'used' }, 'Used once'],
    [{ ...waiting, session_id: 'other' }, 'original chat'],
    [{ ...waiting, fields: [{ ...key, suggested: secret }] }, 'Settings'],
  ] as const)('does not offer a field for %s', async (result, expected) => {
    view = result
    await mount()
    expect(password()).toBeNull()
    expect(pane.textContent).toContain(expected)
    expect(pane.innerHTML).not.toContain(secret)
  })

  it('offers a fallback for an older worker', async () => {
    call.mockRejectedValueOnce(new Error('unknown function'))
    await mount()
    expect(pane.textContent).toContain('Settings → Private')
  })

  it('shows the fixed destination, choices and cautions', async () => {
    view = {
      ...waiting,
      fields: [
        {
          id: 'server',
          label: 'Server',
          kind: 'text',
          destination: true,
          suggested: 'db.example',
          fixed_by: 'shop',
        },
        key,
      ],
      keep: 'conversation',
      keep_options: ['conversation', 'once'],
      commands: true,
      newcomer: { known: false, connected_at: '2026-01-01T10:00:00Z' },
      replaces: { elsewhere: true, filled_at: '2026-01-01T10:00:00Z' },
    }
    await mount()
    await type('abc')
    expect(button('Save').disabled).toBe(true)
    expect(pane.textContent).toContain('Until this chat is deleted')
    expect(pane.querySelectorAll('input:not([aria-hidden])')).toHaveLength(1)
    for (const words of [
      'password of “shop”',
      'db.example',
      'No one has filled',
      'elsewhere',
      'run commands',
      'Too short',
    ]) {
      expect(pane.textContent).toContain(words)
    }
  })
})

function Chips() {
  const { kept } = usePastedKeys('s1')
  return <KeptKeys sessionId="s1" items={kept} enabled />
}

it('moves the chosen key to the focused field without saving', async () => {
  keepSecret('s1', 'EXAMPLE', secret)
  await act(async () =>
    root.render(
      <>
        {renderer.tryRender(row)}
        <Chips />
      </>,
    ),
  )
  act(() => button('Use in the form').click())
  expect(input().value).toBe('')
  await press('Use in the form')
  expect(document.activeElement).toBe(input())
  expect(input().value).toBe(secret)
  expect(pane.innerHTML).not.toContain(secret)
  expect(pane.textContent).not.toContain('EXAMPLE')
  expect(call.mock.calls.map(([fn]) => fn)).toEqual([GET])
})
