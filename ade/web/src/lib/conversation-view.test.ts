import { describe, expect, it } from 'vitest'
import type { Conversation, ConversationKind } from '@/types/chat'
import { buildConversationTree } from './conversation-tree'
import {
  compareConversations,
  DEFAULT_CONVERSATION_LIST_VIEW,
  describeConversationListView,
  effectiveConversationKind,
  filterConversationsByType,
  isDefaultConversationListView,
  normalizeKinds,
  parseConversationListView,
  sortConversationRoots,
  toggleKind,
  typesLabel,
} from './conversation-view'

const NOW = 1_700_000_000_000

function conv(id: string, partial: Partial<Conversation> = {}): Conversation {
  return {
    id,
    title: id,
    model: null,
    messages: [],
    createdAt: NOW,
    updatedAt: NOW,
    ...partial,
  }
}

const ids = (list: { id: string }[]) => list.map((c) => c.id)

describe('parseConversationListView', () => {
  it('falls back field by field, never blanking the list', () => {
    expect(parseConversationListView(undefined)).toEqual(
      DEFAULT_CONVERSATION_LIST_VIEW,
    )
    expect(parseConversationListView('garbage')).toEqual(
      DEFAULT_CONVERSATION_LIST_VIEW,
    )
    expect(
      parseConversationListView({ kinds: ['e2e', 'nope'], sort: 'sideways' }),
    ).toEqual({
      kinds: ['e2e'],
      schedules: false,
      grouping: 'recent',
      sort: 'activity',
      rows: 'detailed',
      workingSection: false,
    })
  })

  it('honours the older grouping-only key only when the record has none', () => {
    expect(parseConversationListView(undefined, 'project').grouping).toBe(
      'project',
    )
    expect(
      parseConversationListView({ grouping: 'none' }, 'project').grouping,
    ).toBe('none')
    expect(parseConversationListView(undefined, 'bogus').grouping).toBe(
      'recent',
    )
  })

  it('gives a record from before the row setting detailed rows, and keeps the rest', () => {
    const old = { kinds: ['user', 'e2e'], grouping: 'project', sort: 'title' }
    expect(parseConversationListView(old)).toEqual({
      ...old,
      schedules: true,
      rows: 'detailed',
      workingSection: false,
    })
    expect(parseConversationListView({ ...old, rows: 'compact' }).rows).toBe(
      'compact',
    )
    for (const rows of ['huge', 3, null, {}])
      expect(parseConversationListView({ ...old, rows }).rows).toBe('detailed')
  })

  it('keeps showing, in a record from before the Schedules tick, what it showed', () => {
    const ticked = (record: object) =>
      parseConversationListView(record).schedules
    expect(ticked({ kinds: ['user'] })).toBe(true)
    expect(ticked({ kinds: ['automation'] })).toBe(true)
    expect(ticked({ kinds: ['e2e'] })).toBe(false)
    expect(ticked({ kinds: [] })).toBe(false)
    expect(ticked({ kinds: ['user'], schedules: false })).toBe(false)
    expect(ticked({ kinds: ['e2e'], schedules: true })).toBe(true)
  })

  it('canonicalises kind order and drops duplicates', () => {
    expect(normalizeKinds(['e2e', 'user', 'e2e', 7])).toEqual(['user', 'e2e'])
  })
})

describe('defaults and toggling', () => {
  it('knows when nothing differs from the defaults', () => {
    expect(isDefaultConversationListView(DEFAULT_CONVERSATION_LIST_VIEW)).toBe(
      true,
    )
    expect(
      isDefaultConversationListView({
        ...DEFAULT_CONVERSATION_LIST_VIEW,
        kinds: ['user', 'e2e'],
      }),
    ).toBe(false)
    expect(
      isDefaultConversationListView({
        ...DEFAULT_CONVERSATION_LIST_VIEW,
        grouping: 'none',
      }),
    ).toBe(false)
    expect(
      isDefaultConversationListView({
        ...DEFAULT_CONVERSATION_LIST_VIEW,
        rows: 'compact',
      }),
    ).toBe(false)
    expect(
      isDefaultConversationListView({
        ...DEFAULT_CONVERSATION_LIST_VIEW,
        schedules: false,
      }),
    ).toBe(false)
  })

  it('toggles a kind in and out, allowing an empty selection', () => {
    const withE2e = toggleKind(DEFAULT_CONVERSATION_LIST_VIEW, 'e2e', true)
    expect(withE2e.kinds).toEqual(['user', 'e2e'])
    const none = toggleKind(toggleKind(withE2e, 'user', false), 'e2e', false)
    expect(none.kinds).toEqual([])
  })

  it('labels the Type row from the selection', () => {
    const label = (kinds: ConversationKind[], schedules: boolean) =>
      typesLabel({ kinds, schedules })
    expect(label(['user'], false)).toBe('User')
    expect(label(['user', 'e2e'], true)).toBe('User, E2E, Schedules')
    expect(label(['user', 'automation', 'e2e'], true)).toBe('All')
    expect(label(['user', 'automation', 'e2e'], false)).toBe(
      'User, Automation, E2E',
    )
    expect(label([], true)).toBe('Schedules')
    expect(label([], false)).toBe('None')
  })

  it('describes every setting for the trigger tooltip', () => {
    expect(describeConversationListView(DEFAULT_CONVERSATION_LIST_VIEW)).toBe(
      'User, Schedules · Date · Last activity · Detailed rows',
    )
    expect(
      describeConversationListView({
        kinds: ['e2e'],
        schedules: false,
        grouping: 'project',
        sort: 'title',
        rows: 'compact',
        workingSection: true,
      }),
    ).toBe('E2E · Project · Title · Compact rows · Working section')
  })
})

describe('effectiveConversationKind', () => {
  it('lists a kept decision copy as a user conversation without changing its stored kind', () => {
    const kept = conv('kept', {
      kind: 'automation',
      sessionMetadata: { side_chat_question: 'run/q', side_chat_keep: true },
    })
    expect(effectiveConversationKind(kept, new Map())).toBe('user')
    const user = { kinds: ['user' as const], schedules: false }
    expect(filterConversationsByType([kept], user)).toEqual([kept])
    expect(kept.kind).toBe('automation')
  })
  it('lists a sub-agent under its root, however deep', () => {
    const root = conv('root', { kind: 'e2e' })
    const child = conv('child', { parentId: 'root' })
    const grandchild = conv('grandchild', { parentId: 'child', kind: 'user' })
    const byId = new Map([root, child, grandchild].map((c) => [c.id, c]))
    expect(effectiveConversationKind(grandchild, byId)).toBe('e2e')
  })

  it('treats a missing kind and a missing parent as a user root', () => {
    const orphan = conv('orphan', { parentId: 'gone' })
    expect(
      effectiveConversationKind(orphan, new Map([[orphan.id, orphan]])),
    ).toBe('user')
  })

  it('stops on a parent cycle instead of looping', () => {
    const a = conv('a', { parentId: 'b', kind: 'automation' })
    const b = conv('b', { parentId: 'a' })
    const byId = new Map([a, b].map((c) => [c.id, c]))
    expect(effectiveConversationKind(a, byId)).toBe('user')
  })
})

describe('filterConversationsByType', () => {
  const byType = (
    conversations: Conversation[],
    kinds: ConversationKind[],
    schedules = true,
  ) => filterConversationsByType(conversations, { kinds, schedules })
  const list = [
    conv('chat'),
    conv('suite', { kind: 'e2e' }),
    conv('suite-worker', { parentId: 'suite' }),
    conv('nightly', { kind: 'automation' }),
  ]

  it('shows only user roots by default, hiding an e2e subtree whole', () => {
    expect(ids(byType(list, ['user']))).toEqual(['chat'])
  })

  it('lists a schedule’s own chat, its sub-agents too, by its own tick only', () => {
    const digest = conv('digest', {
      kind: 'automation',
      sessionMetadata: { cron_schedule: 'a1' },
    })
    const all = [...list, digest, conv('digest-worker', { parentId: 'digest' })]
    const own = ['digest', 'digest-worker']
    expect(ids(byType(all, ['user']))).toEqual(['chat', ...own])
    expect(ids(byType(all, ['user'], false))).toEqual(['chat'])
    expect(ids(byType(all, ['automation'], false))).toEqual(['nightly'])
    expect(ids(byType(all, []))).toEqual(own)
    const everyKind: ConversationKind[] = ['user', 'automation', 'e2e']
    expect(byType(all, everyKind)).toBe(all)
    expect(ids(byType(all, everyKind, false))).toEqual(ids(list))
  })

  it('lists a copy a person kept of a schedule’s chat as theirs', () => {
    const kept = conv('kept', {
      kind: 'automation',
      sessionMetadata: {
        cron_schedule: 'a1',
        side_chat_question: 'run/q',
        side_chat_keep: true,
      },
    })
    expect(byType([kept], ['user'], false)).toEqual([kept])
    expect(byType([kept], [])).toEqual([])
  })

  it('keeps a sub-agent with its root when the root is shown', () => {
    expect(ids(byType(list, ['e2e']))).toEqual(['suite', 'suite-worker'])
  })

  it('returns the input untouched when every kind is shown', () => {
    expect(byType(list, ['user', 'automation', 'e2e'])).toBe(list)
  })

  it('hides everything for an empty selection', () => {
    const digest = conv('digest', {
      kind: 'automation',
      sessionMetadata: { cron_schedule: 'a1' },
    })
    expect(byType([...list, digest], [], false)).toEqual([])
  })
})

describe('sorting', () => {
  const older = conv('older', {
    title: 'Zeta',
    createdAt: NOW - 3,
    updatedAt: NOW - 1,
  })
  const newer = conv('newer', {
    title: 'alpha',
    createdAt: NOW - 1,
    updatedAt: NOW - 3,
  })
  const mid = conv('mid', {
    title: 'Beta',
    createdAt: NOW - 2,
    updatedAt: NOW - 2,
  })

  it('orders by last activity, creation, or title', () => {
    const byActivity = [older, newer, mid].sort((a, b) =>
      compareConversations(a, b, 'activity'),
    )
    expect(ids(byActivity)).toEqual(['older', 'mid', 'newer'])
    const byCreated = [older, newer, mid].sort((a, b) =>
      compareConversations(a, b, 'created'),
    )
    expect(ids(byCreated)).toEqual(['newer', 'mid', 'older'])
    const byTitle = [older, newer, mid].sort((a, b) =>
      compareConversations(a, b, 'title'),
    )
    expect(ids(byTitle)).toEqual(['newer', 'mid', 'older'])
  })

  it('reorders roots only; children keep the tree order (newest first)', () => {
    const roots = buildConversationTree([
      conv('b-root', { title: 'B', updatedAt: NOW - 1 }),
      conv('a-root', { title: 'A', updatedAt: NOW - 2 }),
      conv('z-child', { title: 'Z', parentId: 'a-root', createdAt: NOW - 5 }),
      conv('c-child', { title: 'C', parentId: 'a-root', createdAt: NOW - 4 }),
    ])
    const sorted = sortConversationRoots(roots, 'title')
    expect(sorted.map((n) => n.conversation.id)).toEqual(['a-root', 'b-root'])
    expect(sorted[0]?.children.map((n) => n.conversation.id)).toEqual([
      'c-child',
      'z-child',
    ])
    /* The input array is left alone: sorting is a view, not a mutation. */
    expect(roots.map((n) => n.conversation.id)).toEqual(['b-root', 'a-root'])
  })
})
