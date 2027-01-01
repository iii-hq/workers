/**
 * The tracker's cases are from T3 Code (packages/client-runtime/src/state/
 * threadInbox.test.ts at 72387102edd), adapted.
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'
import { buildConversationTree } from './conversation-tree'
import {
  createWorkingTracker,
  type WorkingInput,
  workingInput,
} from './working-chats'

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})
/** The first main chat of these, as the section judges it. */
const judged = (...chats: Conversation[]) =>
  workingInput(buildConversationTree(chats)[0], false)

describe('who is at work', () => {
  it('is a chat whose turn runs, compacting too', () => {
    expect(judged(chat('a', { status: 'working' })).working).toBe(true)
    expect(
      judged(
        chat('a', { status: 'working', statusReason: 'compacting context' }),
      ).working,
    ).toBe(true)
    expect(judged(chat('a', { status: 'done' })).working).toBe(false)
  })

  it('is not one that holds for an approval, although its status says so', () => {
    const input = judged(chat('a', { status: 'working', needsYou: 'approval' }))
    expect(input).toMatchObject({ working: false, actionable: true })
  })

  it('is one that goes on with its question open', () => {
    const input = judged(chat('a', { status: 'working', needsYou: 'question' }))
    expect(input).toMatchObject({ working: true, actionable: false })
  })

  it('is a chat whose sub-agent works, unless that one asks', () => {
    const main = chat('a', { status: 'done' })
    const sub = chat('sub', { parentId: 'a', status: 'working' })
    const deeper = chat('deeper', { parentId: 'sub', status: 'working' })
    expect(judged(main, sub, deeper).working).toBe(true)
    expect(
      judged(main, sub, { ...deeper, needsYou: 'approval' }),
    ).toMatchObject({ working: false, actionable: true })
  })

  it('is one that goes on by itself after its limit, not one that stands there', () => {
    const limited = chat('a', {
      status: 'error',
      statusFailure: { code: 'llm.usage_limit' },
    })
    expect(judged(limited)).toMatchObject({ working: false, actionable: true })
    expect(judged({ ...limited, carriesOn: { untilMs: 9 } })).toMatchObject({
      working: true,
      actionable: false,
    })
  })

  it('is not one that only waits for an observer', () => {
    const waitingOn = { observers: 1, labels: ['the build'] }
    expect(judged(chat('a', { status: 'done', waitingOn })).working).toBe(false)
  })

  it('is placed by what the person typed, else by when the turn began', () => {
    const typed = { id: 'm', role: 'user' as const, content: 'go' }
    const works = chat('a', {
      status: 'working',
      statusSince: { status: 'working', since: 50, reasonSince: 50 },
    })
    expect(judged(works).sentAt).toBe(50)
    const messages = [
      { ...typed, createdAt: 40 },
      { ...typed, createdAt: 60, notification: true },
    ]
    expect(judged({ ...works, messages }).sentAt).toBe(40)
  })

  it('is never one that failed, whatever its sub-agent does', () => {
    expect(
      judged(
        chat('a', { status: 'error' }),
        chat('sub', { parentId: 'a', status: 'working' }),
      ),
    ).toMatchObject({ working: false, actionable: true })
  })
})

describe('the section over time', () => {
  const input = (
    id: string,
    working: boolean,
    extra: Partial<WorkingInput> = {},
  ): WorkingInput => ({
    id,
    working,
    actionable: false,
    elsewhere: false,
    sentAt: undefined,
    updatedAt: Date.now(),
    ...extra,
  })
  const inside = (tracker: ReturnType<typeof createWorkingTracker>) => [
    ...tracker.getSnapshot().keys(),
  ]
  beforeEach(() => {
    vi.useFakeTimers()
    vi.setSystemTime(1_000_000)
  })
  afterEach(() => {
    vi.clearAllTimers()
    vi.useRealTimers()
  })

  it('takes a chat in at once and lets it go two seconds late, by itself', () => {
    const tracker = createWorkingTracker()
    const told = vi.fn()
    tracker.subscribe(told)
    tracker.observe([input('a', true), input('b', false)])
    expect(inside(tracker)).toEqual(['a'])
    tracker.observe([input('a', false), input('b', false)])
    vi.advanceTimersByTime(1_999)
    expect(inside(tracker)).toEqual(['a'])
    expect(told).toHaveBeenCalledTimes(1)
    vi.advanceTimersByTime(1)
    expect(inside(tracker)).toEqual([])
    expect(told).toHaveBeenCalledTimes(2)
  })

  it('does not move when the next turn begins in time, and waits anew after it', () => {
    const tracker = createWorkingTracker()
    tracker.observe([input('a', true)])
    tracker.observe([input('a', false)])
    vi.advanceTimersByTime(1_500)
    tracker.observe([input('a', true)])
    vi.advanceTimersByTime(1_000)
    expect(inside(tracker)).toEqual(['a'])
    tracker.observe([input('a', false)])
    vi.advanceTimersByTime(1_999)
    expect(inside(tracker)).toEqual(['a'])
    vi.advanceTimersByTime(1)
    expect(inside(tracker)).toEqual([])
  })

  it('does not wait longer because the list was drawn again', () => {
    const tracker = createWorkingTracker()
    tracker.observe([input('a', true)])
    tracker.observe([input('a', false)])
    vi.advanceTimersByTime(1_500)
    tracker.observe([input('a', false)])
    vi.advanceTimersByTime(500)
    expect(inside(tracker)).toEqual([])
  })

  it.each([
    { actionable: true },
    { elsewhere: true },
    // It ended while this tab was offline.
    { updatedAt: 1_000_000 - 60_000 },
  ])('lets go at once: %j', (extra) => {
    const tracker = createWorkingTracker()
    tracker.observe([input('a', true)])
    tracker.observe([input('a', false, extra)])
    expect(inside(tracker)).toEqual([])
    expect(vi.getTimerCount()).toBe(0)
  })

  it('leaves a chat out that stands elsewhere, though it works', () => {
    const tracker = createWorkingTracker()
    tracker.observe([input('a', true, { elsewhere: true })])
    expect(inside(tracker)).toEqual([])
  })

  it('keeps a chat’s place while its turn writes on', () => {
    const tracker = createWorkingTracker()
    tracker.observe([input('a', true, { updatedAt: 5 })])
    const first = tracker.getSnapshot()
    tracker.observe([input('a', true, { updatedAt: 9 })])
    expect(tracker.getSnapshot()).toBe(first)
    expect(first.get('a')).toBe(5)
    // The person wrote to it: it goes up.
    tracker.observe([input('a', true, { updatedAt: 9, sentAt: 8 })])
    expect(tracker.getSnapshot().get('a')).toBe(8)
  })

  it('forgets everything while it is off, and chats that are gone', () => {
    const tracker = createWorkingTracker()
    tracker.observe([input('a', true), input('b', true)])
    tracker.observe([input('b', true)])
    expect(inside(tracker)).toEqual(['b'])
    tracker.observe(null)
    expect(inside(tracker)).toEqual([])
  })
})
