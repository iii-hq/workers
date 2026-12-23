import { describe, expect, it } from 'vitest'
import type { Conversation } from '@/types/chat'
import type { ChatProject } from './backend/projects'
import {
  applySavedOrder,
  EMPTY_ARRANGEMENT,
  moveBeside,
  parseArrangement,
} from './chat-list-arrangement'
import {
  ARCHIVED_GROUP_KEY,
  CHAT_PROJECT_KEY_PREFIX,
  groupConversationRoots,
} from './conversation-groups'
import { buildConversationTree } from './conversation-tree'

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 100,
  ...extra,
})
const project = (id: string, at = 1): ChatProject =>
  ({ id, name: id, folders: [`/w/${id}`], updated_at_ms: at }) as ChatProject

describe('applySavedOrder', () => {
  it('leads with what is new, then follows the saved order', () => {
    const ids = applySavedOrder(['new', 'a', 'b', 'c'], (x) => x, [
      'c',
      'a',
      'b',
    ])
    expect(ids).toEqual(['new', 'c', 'a', 'b'])
  })
})

describe('moveBeside', () => {
  it('moves an id beside its target, and is a no-op on itself', () => {
    expect(moveBeside(['a', 'b', 'c'], 'c', 'a', 'before')).toEqual([
      'c',
      'a',
      'b',
    ])
    const same = ['a', 'b']
    expect(moveBeside(same, 'a', 'a', 'after')).toBe(same)
  })
})

describe('parseArrangement', () => {
  it('keeps only well-formed fields', () => {
    expect(
      parseArrangement({
        archivedChats: ['a', 3],
        rowOrder: { k: ['x'], j: 'no' },
      }),
    ).toEqual({
      ...EMPTY_ARRANGEMENT,
      archivedChats: ['a'],
      rowOrder: { k: ['x'] },
    })
  })
})

describe('groupConversationRoots with an arrangement', () => {
  const projects = [project('p1', 3), project('p2', 2)]
  const roots = buildConversationTree([
    chat('a', { projectId: 'p1', updatedAt: 300 }),
    chat('b', { projectId: 'p1', updatedAt: 200 }),
    chat('c', { projectId: 'p2', updatedAt: 100 }),
    chat('loose', { updatedAt: 50 }),
  ])
  const keys = (groups: { key: string }[]) => groups.map((g) => g.key)
  const p1 = CHAT_PROJECT_KEY_PREFIX + 'p1'
  const p2 = CHAT_PROJECT_KEY_PREFIX + 'p2'

  it('files archived chats and projects last, under Archived', () => {
    const groups = groupConversationRoots(
      roots,
      'project',
      0,
      new Set(),
      projects,
      {
        ...EMPTY_ARRANGEMENT,
        archivedChats: ['loose'],
        archivedGroups: [p2],
      },
    )
    expect(keys(groups)).toEqual([p1, ARCHIVED_GROUP_KEY, p2])
    expect(groups[1].roots.map((n) => n.conversation.id)).toEqual(['loose'])
    expect(groups[2].archived).toBe(true)
  })

  it('by date, an archived project’s chats are filed loose under Archived', () => {
    const groups = groupConversationRoots(
      roots,
      'none',
      0,
      new Set(),
      projects,
      {
        ...EMPTY_ARRANGEMENT,
        archivedGroups: [p1],
      },
    )
    const archived = groups.find((g) => g.key === ARCHIVED_GROUP_KEY)
    expect(archived?.roots.map((n) => n.conversation.id)).toEqual(['a', 'b'])
  })

  it('orders projects and a project’s chats as the reader dragged them', () => {
    const groups = groupConversationRoots(
      roots,
      'project',
      0,
      new Set(),
      projects,
      {
        ...EMPTY_ARRANGEMENT,
        groupOrder: [p2, p1],
        rowOrder: { [p1]: ['b', 'a'] },
      },
    )
    expect(keys(groups).slice(0, 2)).toEqual([p2, p1])
    expect(groups[1].roots.map((n) => n.conversation.id)).toEqual(['b', 'a'])
    // "No project" stays last.
    expect(groups.at(-1)?.noProject).toBe(true)
  })

  it('takes an archived chat out of Pinned', () => {
    const groups = groupConversationRoots(
      roots,
      'none',
      0,
      new Set(['a']),
      projects,
      {
        ...EMPTY_ARRANGEMENT,
        archivedChats: ['a'],
      },
    )
    expect(keys(groups)).not.toContain('pinned')
  })
})

describe('Group by Harness', () => {
  it('makes one section per harness, newest first, iii for chats without one', () => {
    const roots = buildConversationTree([
      chat('claude-1', { harness: 'acp-claude', updatedAt: 300 }),
      chat('plain', { updatedAt: 200 }),
      chat('claude-2', { harness: 'acp-claude', updatedAt: 100 }),
    ])
    const groups = groupConversationRoots(roots, 'harness', 0)
    expect(groups.map((g) => g.harnessId)).toEqual(['acp-claude', 'iii'])
    expect(groups[0].roots.map((n) => n.conversation.id)).toEqual([
      'claude-1',
      'claude-2',
    ])
  })
})
