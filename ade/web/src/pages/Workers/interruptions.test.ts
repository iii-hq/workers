import { describe, expect, it, vi } from 'vitest'
import type { DeclaredContainer } from './compose-api'
import {
  type Interruptions,
  interruptionSentences,
  mayLose,
  readInterruptions,
  withDependents,
  workersOf,
  worthWaiting,
} from './interruptions'

const container = (
  name: string,
  over: Partial<DeclaredContainer> = {},
): DeclaredContainer => ({
  name,
  source: 'package',
  ref: name,
  version: '1.0.0',
  resolved: null,
  start_after: [],
  environment: [],
  run: null,
  ...over,
})

type Chat = Interruptions['chats'][number]
const chat = (title: string, over: Partial<Chat> = {}): Chat => ({
  session_id: title,
  title,
  harness: 'Codex',
  effect: 'ends',
  ...over,
})
const found = (
  chats: Chat[],
  over: Partial<Interruptions> = {},
): Interruptions => ({ chats, commands: 0, terminals: 0, ...over })
const said = (value: Interruptions, stop = false) =>
  interruptionSentences(value, stop).join(' ')

describe('what an update interrupts, in words', () => {
  it('says nothing when nothing is interrupted', () => {
    expect(said(found([]))).toBe('')
  })

  it('names one chat, and says when it waits for an answer', () => {
    expect(said(found([chat('Read the logs')]))).toBe(
      "“Read the logs” (Codex) stops working and doesn't go on by itself.",
    )
    expect(said(found([chat('', { waiting: 'question' })]))).toBe(
      "A chat without a name (Codex) waits for your answer. Its question goes away, and it doesn't go on by itself.",
    )
  })

  it('names three chats, counts the others and the open questions', () => {
    const chats = ['A', 'B', 'C', 'D', 'E'].map((title, i) =>
      chat(title, i < 2 ? { waiting: 'question' } : {}),
    )
    expect(said(found(chats))).toBe(
      "5 chats stop working and don't go on by themselves: “A” (Codex), “B” (Codex), “C” (Codex) and 2 more. 2 of them wait for your answer, and their questions go away.",
    )
  })

  it('tells what ends from what goes on by itself', () => {
    const own = (effect: Chat['effect'], title = 'Fix the form') =>
      chat(title, { harness: 'iii', effect })
    expect(said(found([own('call_cut')], { commands: 2, terminals: 1 }))).toBe(
      '“Fix the form” (iii) loses the call it is making, then goes on. 2 background commands may stop. You lose their output and Stop buttons. 1 open terminal closes.',
    )
    expect(said(found([own('may_end')], { commands: 1 }))).toBe(
      '“Fix the form” (iii) may end with an error. 1 background command may stop. You lose its output and Stop button.',
    )
    const paused = found([own('goes_on'), own('goes_on', 'Write tests')])
    expect(said(paused)).toBe(
      '“Fix the form” (iii) and “Write tests” (iii) pause and go on by themselves.',
    )
    expect(said(paused, true)).toBe(
      '“Fix the form” (iii) and “Write tests” (iii) wait until the harness runs again.',
    )
  })

  it('says what it could not look at', () => {
    expect(
      said(found([], { unread: ['chats', 'commands', 'terminals'] })),
    ).toBe(
      "Couldn't check which chats are working. Couldn't check for background commands and open terminals.",
    )
  })

  it('asks where it did not only when something is lost, or could be', () => {
    expect(mayLose(found([]))).toBe(false)
    expect(mayLose(found([chat('A', { effect: 'goes_on' })]))).toBe(false)
    expect(mayLose(found([chat('A')]))).toBe(true)
    expect(mayLose(found([], { commands: 1 }))).toBe(true)
    expect(mayLose(found([], { terminals: 1 }))).toBe(true)
    expect(mayLose(found([], { unread: ['chats'] }))).toBe(true)
  })

  // Prevents a request that waits forever: for a terminal, or without a harness to ask.
  it('offers to wait only for chats', () => {
    expect(worthWaiting(found([chat('A')]))).toBe(true)
    expect(worthWaiting(found([], { unread: ['chats'] }))).toBe(true)
    expect(worthWaiting(found([chat('A', { effect: 'goes_on' })]))).toBe(false)
    expect(
      worthWaiting(
        found([], { commands: 1, terminals: 1, unread: ['commands'] }),
      ),
    ).toBe(false)
  })
})

describe('reading it', () => {
  it('asks the harness about the workers', async () => {
    const answer = found([chat('A')])
    const call = vi.fn(async () => answer)
    const iii = { call } as unknown as Parameters<typeof readInterruptions>[0]
    expect(await readInterruptions(iii, ['ide'], true)).toEqual(answer)
    expect(call).toHaveBeenCalledWith(
      'harness::restart::preview',
      { workers: ['ide'], stop: true },
      { timeoutMs: 5000 },
    )
  })

  it('says what it could not ask, without the function too', async () => {
    const failing = (error: unknown) =>
      ({
        call: async () => {
          throw error
        },
      }) as unknown as Parameters<typeof readInterruptions>[0]
    const missing = Object.assign(new Error('Function not found'), {
      code: 'function_not_found',
    })
    expect(await readInterruptions(failing(missing), ['acp'], false)).toEqual(
      found([], { unread: [] }),
    )
    expect(
      (await readInterruptions(failing(missing), ['ide'], false)).unread,
    ).toEqual(['commands', 'terminals'])
    const late = failing(new Error('timed out'))
    expect((await readInterruptions(late, ['ide'], false)).unread).toEqual([
      'chats',
      'commands',
      'terminals',
    ])
    expect((await readInterruptions(late, ['acp'], false)).unread).toEqual([
      'chats',
    ])
  })

  it('knows the worker of a container with another name', () => {
    const declared = [
      container('agents', { ref: 'iii-hq/acp-client' }),
      container('ide', { source: 'path', ref: '/w/ide/iii.toml' }),
      container('mine', { source: 'path', ref: '/w/other/' }),
    ]
    expect(workersOf(['agents', 'ide', 'mine', 'gone'], declared)).toEqual([
      'agents',
      'acp-client',
      'ide',
      'mine',
      'other',
      'gone',
    ])
  })

  it('counts what stops with a worker, however far down', () => {
    const declared = [
      container('state'),
      container('session-manager', { start_after: ['state'] }),
      container('harness', { start_after: ['session-manager', 'state'] }),
      container('canvas'),
    ]
    expect(withDependents('state', declared)).toEqual([
      'state',
      'session-manager',
      'harness',
    ])
  })
})
