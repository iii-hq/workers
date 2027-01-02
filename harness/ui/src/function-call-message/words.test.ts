import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { harnessRowSummary, hasWords } from './words'

const ok = (details: unknown) => ({ content: [], details })
const waiting = { pendingApproval: true, output: undefined }
const chat = (session: string) => ({ text: 'a chat', to: { session } })

const words = (op: string, input: unknown, details: unknown = {}, extra: Partial<FunctionCallMessage> = {}) =>
  harnessRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `harness::${op}`,
    input,
    output: ok(details),
    createdAt: 0,
    ...extra,
  })

describe('harness::ask', () => {
  const tree = { header: 'Tree', question: 'Which tree should I plant? The garden is small.' }

  it('asks in the words of the question, in the tense of the call', () => {
    const input = { questions: [tree] }
    expect(words('ask', input, { status: 'awaiting_answer', questions: [tree] })).toEqual({
      title: 'Asked “Which tree should I plant?”',
    })
    expect(words('ask', input, {}, { running: true, output: undefined })?.title).toBe(
      'Asking “Which tree should I plant?”',
    )
    expect(words('ask', input, {}, { output: { error: { message: 'no' } } })?.title).toBe(
      'Failed to ask “Which tree should I plant?”',
    )
  })

  it('counts several, and has no words before the first', () => {
    expect(words('ask', { questions: [tree, tree] })?.title).toBe('Asked 2 questions')
    expect(words('ask', { questions: [{ header: 'Tr' }] })).toBeNull()
    expect(words('ask', undefined)).toBeNull()
  })

  it('names a question taken back', () => {
    expect(words('ask::withdraw', { question_id: 'q' }, { questions: [tree] })?.title).toBe(
      'Took back the question “Which tree should I plant?”',
    )
    expect(words('ask::withdraw', { question_id: 'q' }, {}, waiting)?.title).toBe('Take back a question')
  })
})

describe('harness::todo', () => {
  it.each([
    [{ total: 3, completed: 1, in_progress: ['Dig'] }, 'Updated the to-do list', '1 of 3 done · now: Dig'],
    [{ total: 3, completed: 3 }, 'Finished the to-do list', '3 of 3 done'],
    [{ total: 0, completed: 0 }, 'Cleared the to-do list', undefined],
    [{}, 'Updated the to-do list', undefined],
  ])('%j', (details, title, subtitle) => {
    expect(words('todo', { items: [] }, details)).toEqual({ title, ...(subtitle ? { subtitle } : {}) })
  })
})

describe('a look at a chat', () => {
  it('opens the chat', () => {
    expect(words('status', { session_id: 's' }, { session_id: 's', status: 'running' })).toEqual({
      title: 'Checked on a chat',
      link: chat('s'),
    })
    expect(words('metrics', {}, { root_session_id: 'r', by_session: [{}] })).toEqual({
      title: 'Looked up what a chat used',
      link: chat('r'),
    })
    expect(words('session-tree', {}, { root_session_id: 'r', sessions: [{}] })?.link).toEqual(chat('r'))
  })

  it('has no link to one that is not there, or not read yet', () => {
    expect(words('status', { session_id: 's' }, null)).toBeNull()
    expect(words('metrics', {}, { root_session_id: 'r', by_session: [] })).toEqual({ title: 'Found no chat to look up' })
    expect(words('status', { session_id: 's' }, {}, { running: true, output: undefined })).toEqual({
      title: 'Checking on a chat',
    })
  })

  it('shows that the chat failed, without the query of an address', () => {
    const details = { session_id: 's', status: 'failed', result_error: 'no answer from https://x.dev/v1?key=abc' }
    expect(words('status', { session_id: 's' }, details)).toEqual({
      title: 'Checked on a chat',
      subtitle: 'It failed: no answer from https://x.dev/v1',
      failed: true,
      link: chat('s'),
    })
  })
})

describe('accounts', () => {
  const work = { harness: 'codex', account: 'work' }

  it.each([
    ['remove', { ...work, delete_files: true }, 'Remove the Codex account work and its files'],
    ['set_default', { ...work, now: true }, 'Make work the default Codex account and stop chats that still answer'],
    ['sign_in::start', { harness: 'claude-code' }, 'Start signing in to a new Claude Code account'],
  ])('%s says what it does before the person agrees', (op, input, title) => {
    expect(words(`accounts::${op}`, input, {}, waiting)).toEqual({ title })
  })

  it.each([
    ['remove', { removed: false }, 'Found no Codex account work to remove'],
    ['set_default', { state: 'switched' }, 'Made work the default Codex account'],
    ['set_default', { state: 'unchanged' }, 'Found work already the default Codex account'],
    ['set_default', { state: 'waiting' }, 'Chose work as the default Codex account'],
  ])('%s %j claims no more than the answer', (op, details, title) => {
    expect(words(`accounts::${op}`, work, details)?.title).toBe(title)
  })

  it('a read that failed for an account shows it', () => {
    const accounts = [{ usage: null }, { usage: { error: { code: 'network', message: 'no network' } } }]
    expect(words('accounts::usage::read', {}, { harnesses: [{ accounts }] })).toEqual({
      title: 'Looked up how much of each account is used',
      subtitle: '1 of 2 failed',
      failed: true,
    })
    expect(words('accounts::list', {}, { harnesses: [{ id: 'codex' }] })).toEqual({ title: 'Looked up the accounts' })
  })

  it('numbers from an earlier read are numbers', () => {
    const error = { code: 'rate_limited', message: 'try later' }
    const old = { usage: { windows: [{ kind: 'week', used: 0.4 }], error } }
    const read = (...accounts: unknown[]) => words('accounts::usage::read', { harness: 'codex' }, { harnesses: [{ accounts }] })
    expect(read(old)).toEqual({ title: 'Looked up how much of Codex is used', subtitle: 'Some numbers are from earlier' })
    // Without any, the read failed.
    expect(read(old, { usage: { windows: [], error } })).toMatchObject({ subtitle: '1 of 2 failed', failed: true })
  })
})

describe('the rest', () => {
  it.each([
    ['projects::list', { version: 2 }, {}, 'Listed projects'],
    ['projects::list', {}, {}, 'Listed saved folders'],
    ['observers::list', {}, {}, 'Listed observers'],
    ['observers::dispose', { observer_id: 'o' }, { removed: false }, 'Found no observer to remove'],
    ['link-card', { ticket: 'KAN-1' }, {}, 'Linked this chat to the card KAN-1'],
    ['agent::extend', { profile: 'gardener' }, { extended: true }, 'Added the agent profile gardener'],
    ['agent::extend', { profile: 'gardener' }, { extended: false }, 'Found the agent profile gardener already added'],
  ])('%s %j', (op, input, details, title) => {
    expect(words(op, input, details)?.title).toBe(title)
  })

  it('leaves the calls the console and the chat names word', () => {
    for (const op of ['spawn', 'observe', 'unobserve', 'send', 'toString']) expect(hasWords(`harness::${op}`)).toBe(false)
    expect(words('send', { message: 'x' })).toBeNull()
  })
})
