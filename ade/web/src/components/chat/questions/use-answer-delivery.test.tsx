// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { AskAnswer, AskEntry } from '@/lib/backend/ask-questions'
import {
  draftKey,
  readDraft,
  reloadDraftsForTests,
  writeAnswer,
} from './answer-drafts'
import {
  gateMessages,
  messageWouldAnswer,
  showOpenQuestion,
} from './question-gate'
import { useAnswerDelivery } from './use-answer-delivery'

const KEY = draftKey('s', 'q1')
const FIG: AskAnswer[] = [{ header: 'Tree', other: 'a fig' }]
const entry = (over: Partial<AskEntry> = {}): AskEntry => ({
  questionId: 'q1',
  questions: [],
  askedAt: 1,
  phase: 'closed',
  expired: false,
  outcome: 'answered',
  kind: 'scope',
  blocks: [],
  keepWorking: false,
  takesFiles: false,
  waitsOnAgent: false,
  ...over,
})

let root: Root
let hook: ReturnType<typeof useAnswerDelivery>
const giveBack = vi.fn()
const notify = vi.fn()
function Probe() {
  hook = useAnswerDelivery({ sessionId: 's', giveBack, notify })
  return null
}
const deliver = (
  call: () => Promise<AskEntry>,
  sent: AskAnswer[] | null = FIG,
) => act(async () => hook.deliver(KEY, async () => sent, call))
const reads = (...entries: AskEntry[]) =>
  act(async () => hook.onEntries(entries))

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  sessionStorage.clear()
  reloadDraftsForTests()
  giveBack.mockClear()
  notify.mockClear()
  writeAnswer(KEY, 0, { customAnswer: 'a fig' })
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

it('hands one answer over, however often it is asked to', async () => {
  let done = (_: AskEntry) => {}
  const call = vi.fn(
    () =>
      new Promise<AskEntry>((resolve) => {
        done = resolve
      }),
  )
  await act(async () => {
    void hook.deliver(KEY, async () => FIG, call)
    void hook.deliver(KEY, async () => FIG, call)
  })
  expect(readDraft(KEY).sending).toBe(true)
  await act(async () => done(entry({ answers: FIG })))
  expect(call).toHaveBeenCalledTimes(1)
  expect(giveBack).toHaveBeenLastCalledWith({ text: '', attachments: [] })
  expect(hook.notice).toBeNull()
})

it('takes a lost reply for what the harness says it was', async () => {
  const lost = () => Promise.reject(new Error('timed out'))
  await deliver(lost)
  expect(readDraft(KEY)).toMatchObject({ sending: true, error: 'timed out' })
  await reads(entry({ answers: FIG }))
  expect(hook.notice).toBeNull()
  expect(giveBack).toHaveBeenLastCalledWith({ text: '', attachments: [] })
})

it('opens the question again when the answer never arrived', async () => {
  await deliver(() => Promise.reject(new Error('no connection')))
  await reads(entry({ phase: 'waiting' }))
  expect(readDraft(KEY)).toMatchObject({
    sending: false,
    error: 'no connection',
  })
})

it.each([
  [
    'another answer',
    FIG,
    entry({ answers: [{ header: 'Tree', choice: 'Plum' }] }),
  ],
  ['an answer instead of the dismissal', null, entry({ answers: FIG })],
  ['a dismissal instead of the answer', FIG, entry({ outcome: 'dismissed' })],
])('says so when %s counted', async (_what, sent, settled) => {
  await deliver(() => Promise.reject(new Error('already answered')), sent)
  await reads(settled)
  expect(hook.notice).toBe('Already settled. Your last choice was not sent.')
})

it('gives back what was typed for a question that closed elsewhere', async () => {
  await reads(entry({ outcome: 'withdrawn' }))
  expect(giveBack).toHaveBeenLastCalledWith({ text: 'a fig', attachments: [] })
  expect(hook.notice).toContain('What you typed is with your message.')
})

it('the gate knows an open question by its chat', () => {
  const show = vi.fn()
  let open = true
  const end = gateMessages('s', { takesMessages: () => open, show })
  expect(messageWouldAnswer('s')).toBe(true)
  expect(messageWouldAnswer('another')).toBe(false)
  showOpenQuestion('s')
  expect(show).toHaveBeenCalledTimes(1)
  open = false
  expect(messageWouldAnswer('s')).toBe(false)
  end()
})
