// @vitest-environment jsdom
import { expect, it, vi } from 'vitest'
import {
  type FieldChoice,
  FORM_EVENT,
  isPrivateFormDetail,
  watchPrivateForms,
  WHO_EVENT,
} from './private-form'
import { fillKeptKey } from './store'

vi.mock('./store', () => ({
  fillKeptKey: vi.fn(),
}))

const ids = { v: 1, sessionId: 'chat', formId: 'payment' }
const field = { id: 'key', label: 'API key' }
const open = {
  ...ids,
  state: 'open',
  title: 'Set up payments',
  fields: [field],
  fill: 'function',
}
const examples = {
  events: { card: 'iii:private-form', who: 'iii:private-form-who' },
  taken: [
    open,
    { ...open, fields: [{ ...field, filled: true }] },
    { ...ids, state: 'closed' },
  ],
  refused: [
    { ...open, v: 2 },
    { ...open, sessionId: null },
    { ...open, formId: '' },
    { ...open, title: null },
    { ...open, state: 'saved' },
    { ...open, fields: ['key'] },
    { ...open, fields: [null] },
    { ...open, fields: [field, field] },
    { ...open, fields: [{ ...field, filled: false }] },
    { ...open, fields: [{ label: 1, id: 'key' }] },
    { ...open, fill: null },
  ],
}

it('reads the private form events', () => {
  expect(FORM_EVENT).toBe(examples.events.card)
  expect(WHO_EVENT).toBe(examples.events.who)
  const sent = (detail: Record<string, unknown>) =>
    detail.fill === 'function' ? { ...detail, fill: vi.fn() } : detail
  expect(examples.taken.map(sent).every(isPrivateFormDetail)).toBe(true)
  expect(examples.refused.map(sent).filter(isPrivateFormDetail)).toEqual([])
})

it('retires callbacks on a new announcement, close and unmount', () => {
  const pane = document.body.appendChild(document.createElement('section'))
  pane.dataset.chatSessionId = ids.sessionId
  const from = pane.appendChild(document.createElement('div'))
  from.dataset.iiiUi = 'harness'
  const fill = vi.fn(() => false)
  const send = (detail: unknown) =>
    from.dispatchEvent(new CustomEvent(FORM_EVENT, { detail, bubbles: true }))
  let choices: readonly FieldChoice[] = []
  const stop = watchPrivateForms(pane, ids.sessionId, (next) => {
    choices = next
  })
  vi.mocked(fillKeptKey).mockImplementation((_chat, _id, use) => use('value'))
  send({ ...open, fill })
  const first = choices[0]
  expect(first.direct).toBe(true)
  send({ ...open, fields: [{ ...field, filled: true }], fill })
  const second = choices[0]
  expect(second.direct).toBe(false)
  expect(first.use(1)).toBe(false)
  expect(fill).not.toHaveBeenCalled()
  send({ ...ids, state: 'closed' })
  expect(choices).toEqual([])
  expect(second.use(1)).toBe(false)
  send({ ...open, fill })
  const third = choices[0]
  third.use(1)
  expect(fill).toHaveBeenCalledOnce()
  stop()
  expect(third.use(1)).toBe(false)
  expect(fill).toHaveBeenCalledOnce()
  pane.remove()
})
