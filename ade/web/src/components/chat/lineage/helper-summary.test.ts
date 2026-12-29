import { describe, expect, it } from 'vitest'
import type { Conversation } from '@/types/chat'
import { helperSummary } from './helper-summary'
import { deriveLineage, type Lineage } from './lineage-tree'

const chat = (
  id: string,
  patch: Partial<Conversation> = {},
): Conversation => ({
  id,
  title: id,
  model: null,
  parentId: 'main',
  status: 'working',
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...patch,
})
const family = (conversations: Conversation[]): Lineage =>
  deriveLineage({
    conversation: chat('main', { parentId: 'boss' }),
    conversations,
    connectionState: 'connected',
  })

describe('the helpers summary', () => {
  it('counts every depth, including finished helpers in folded groups', () => {
    expect(
      helperSummary(
        family([
          chat('a1', { status: 'done', statusReason: 'awaiting answer' }),
          chat('a2'),
          chat('a3', { parentId: 'a2' }),
          chat('a4', { parentId: 'a3' }),
          chat('a5', { parentId: 'a4', status: 'done' }),
        ]),
      ),
    ).toBe('5 helpers: 1 needs you, 3 at work, 1 done')
  })

  it('leaves out empty groups and needs no line for a single helper', () => {
    expect(helperSummary(family([]))).toBeNull()
    expect(helperSummary(family([chat('a1')]))).toBeNull()
    expect(helperSummary(family([chat('a1'), chat('a2')]))).toBe(
      '2 helpers: 2 at work',
    )
  })

  it('does not count the parent, forks or their helpers as this chat’s', () => {
    expect(
      helperSummary(
        family([
          chat('boss', { parentId: undefined }),
          chat('a1'),
          chat('fork', {
            parentId: undefined,
            forkedFrom: 'main',
          }),
          chat('fork-child', { parentId: 'fork' }),
        ]),
      ),
    ).toBeNull()
  })

  it('does not turn every wait into a request for the person', () => {
    const lineage = family([
      chat('question1', { status: 'done', statusReason: 'awaiting answer' }),
      chat('question2', { status: 'done', statusReason: 'awaiting answer' }),
      chat('call', { statusReason: 'waiting for pending calls' }),
    ])
    expect(helperSummary(lineage)).toBe('3 helpers: 2 need you, 1 waiting')
  })

  it('counts unloaded descendants without guessing their states', () => {
    const lineage = family([chat('a1')])
    expect(
      helperSummary({ ...lineage, unloaded: new Map([['a1', 3]]) }),
    ).toBe('4 helpers: 1 at work, 3 not loaded')
  })

  it('keeps failure, stopped and disconnected states distinct from done', () => {
    const lineage = family([
      chat('failed', { status: 'error' }),
      chat('stopped', { status: 'done', statusReason: 'stopped' }),
      chat('done', { status: 'done' }),
    ])
    expect(helperSummary(lineage)).toBe(
      '3 helpers: 1 done, 1 failed, 1 stopped',
    )
    const offline = deriveLineage({
      conversation: chat('main'),
      conversations: [chat('a1'), chat('a2')],
      connectionState: 'disconnected',
    })
    expect(helperSummary(offline)).toBe('2 helpers: 2 disconnected')
  })

  it('marks a partial family instead of presenting its count as complete', () => {
    const lineage = family([chat('a1'), chat('a2')])
    expect(helperSummary({ ...lineage, truncated: true })).toBe(
      'At least 2 helpers: 2 at work',
    )
  })
})
