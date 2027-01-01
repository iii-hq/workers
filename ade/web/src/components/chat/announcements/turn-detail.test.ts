import { describe, expect, it } from 'vitest'
import type { FunctionCallMessage, Message } from '@/types/chat'
import { type TurnRows, turnDetail } from './turn-detail'

const user = (id: string): Message => ({
  id,
  role: 'user',
  content: id,
  createdAt: 1,
})
const text = (id: string, streaming = false): Message => ({
  id,
  role: 'assistant',
  content: id,
  streaming,
  createdAt: 1,
})
const thought = (id: string): Message => ({
  id,
  role: 'thought',
  content: id,
  durationMs: 0,
  createdAt: 1,
})
const call = (
  id: string,
  fields: Partial<FunctionCallMessage> = {},
): Message => ({
  id,
  role: 'function-call',
  functionId: 'shell::exec',
  input: {},
  running: true,
  createdAt: 1,
  ...fields,
})

function hear(looks: readonly (readonly Message[])[]): string[] {
  let rows: TurnRows | null = null
  const heard: string[] = []
  for (const look of looks) {
    const next = turnDetail(look, rows)
    rows = next.rows
    heard.push(...next.messages)
  }
  return heard
}

describe('turnDetail messages', () => {
  it('says each message once the agent goes on after it, never the last', () => {
    const turn = [
      user('ask'),
      text('first'),
      call('git'),
      text('second'),
      call('rg'),
      text('last'),
    ]
    const looks = turn.map((_, index) => turn.slice(0, index + 1))
    expect(hear([...looks, turn])).toEqual(['first', 'second'])
  })

  it('waits while a message is written', () => {
    expect(hear([[user('ask')], [user('ask'), text('first', true)]])).toEqual(
      [],
    )
  })

  it('takes what was there, or is loaded above later, as history', () => {
    const shown = [text('b'), call('git')]
    expect(hear([shown, [user('ask'), text('a'), ...shown]])).toEqual([])
    expect(hear([[], [user('ask'), text('a'), call('git')]])).toEqual([])
  })

  it('hears a new turn that arrives in one go', () => {
    expect(
      hear([[user('ask')], [user('ask'), user('more'), text('a'), call('x')]]),
    ).toEqual(['a'])
  })
})

describe('turnDetail step', () => {
  it.each<[string, Message[], string | null]>([
    ['a running call', [call('git')], 'git'],
    ['reasoning', [thought('t')], 't'],
    ['none while the agent writes', [call('git'), text('reply', true)], null],
    ['none from the turn before', [call('git'), user('next')], null],
    [
      'none while arguments arrive',
      [call('a', { input: { _streaming: '{' } })],
      null,
    ],
    [
      'none while it waits for approval',
      [call('a', { pendingApproval: true })],
      null,
    ],
    ['none for a failed call', [call('a', { output: { error: 'no' } })], null],
    [
      'none for the question',
      [call('a', { functionId: 'harness::ask' })],
      null,
    ],
    [
      'none for the checklist',
      [call('a', { functionId: 'harness::todo' })],
      null,
    ],
  ])('is %s', (_name, messages, id) => {
    expect(turnDetail([user('ask'), ...messages], null).step?.id ?? null).toBe(
      id,
    )
  })

  it('keeps its id when the transcript replaces a row made for an approval', () => {
    const local = turnDetail([call('local', { functionCallId: 'fc' })], null)
    const stored = turnDetail([call('e_1:0', { functionCallId: 'fc' })], null)
    expect(local.step?.id).toBe(stored.step?.id)
  })

  it('takes the described row when the call stands there twice', () => {
    const ids = { functionCallId: 'fc' }
    const rows = [call('e:0', { ...ids, description: 'Look' }), call('x', ids)]
    expect(turnDetail(rows, null).step?.call?.description).toBe('Look')
  })
})
