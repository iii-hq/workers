import { describe, expect, it } from 'vitest'
import type { ChatProject } from '@/lib/backend/projects'
import { BUILT_IN_HARNESS } from '@/lib/harnesses'
import { DEFAULT_SIDEBAR_ROW_LAYOUT } from '@/lib/sidebar-row-layout'
import type { Conversation } from '@/types/chat'
import {
  COMPACT_ROW_VIEW,
  type ConversationRowContext,
  conversationRowHeight,
  conversationRowView,
  conversationRowViews,
  conversationThread,
  draftRowView,
  runningSubagentCounts,
  sidebarProviderEntries,
  usedHarnessIds,
} from './conversation-thread'
import { resolveThreadListRowStatus } from './thread-row/threadStatus'

const chat = (extra: Partial<Conversation> = {}): Conversation => ({
  id: 'c',
  title: 'c',
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 5_000,
  ...extra,
})
const statusOf = (extra: Partial<Conversation>) =>
  resolveThreadListRowStatus(conversationThread(chat(extra)))
const iso = (ms: number) => new Date(ms).toISOString()
const atLimit = {
  status: 'error',
  statusFailure: { code: 'llm.usage_limit', resetsAtMs: 9_000 },
} as const

describe('conversationThread', () => {
  it('gives every state of a chat the status T3’s row reads from it', () => {
    const waitingOn = { observers: 1, labels: [] }
    const parked = 'waiting for pending calls'
    expect(statusOf({ status: 'working' })).toBe('working')
    expect(statusOf({ status: 'working', statusReason: parked })).toBe(
      'waiting',
    )
    expect(statusOf({ status: 'done', waitingOn })).toBe('waiting')
    expect(statusOf({ status: 'working', needsYou: 'approval' })).toBe(
      'approval',
    )
    expect(statusOf({ status: 'done', statusReason: 'awaiting answer' })).toBe(
      'input',
    )
    expect(statusOf({ status: 'error', statusReason: 'no model' })).toBe(
      'failed',
    )
    expect(statusOf(atLimit)).toBe('limited')
    expect(statusOf({ status: 'done', statusReason: 'stopped' })).toBe('ready')
    expect(statusOf({ status: 'idle' })).toBe('ready')
  })

  it('counts work from its start and a wait from the end of the work', () => {
    const working = conversationThread(
      chat({
        status: 'working',
        statusSince: { status: 'working', since: 1_000, reasonSince: 2_000 },
      }),
    )
    expect(working.runtime?.activityStartedAt).toBe(iso(1_000))
    const waiting = conversationThread(
      chat({
        status: 'done',
        waitingOn: { observers: 1, labels: [] },
        statusSince: { status: 'done', since: 3_000, reasonSince: 3_000 },
      }),
    )
    expect(waiting.latestRun?.completedAt).toBe(iso(3_000))
    // Not heard begin: no start, rather than a wrong one.
    expect(
      conversationThread(chat({ status: 'working' })).runtime
        ?.activityStartedAt,
    ).toBeNull()
  })
})

it('keeps a used-up limit on the row after a look, with its reset', () => {
  const seen = conversationThread(chat(atLimit), { failureSeen: true })
  expect(resolveThreadListRowStatus(seen)).toBe('limited')
  expect(seen.runtime?.limitResetsAt).toBe(iso(9_000))
})

it('lets a failure rest once it was looked at, and not before', () => {
  const failed = chat({ status: 'error', statusReason: 'no model' })
  const status = (failureSeen: boolean) =>
    resolveThreadListRowStatus(conversationThread(failed, { failureSeen }))
  expect(status(false)).toBe('failed')
  expect(status(true)).toBe('ready')
})

describe('runningSubagentCounts', () => {
  it('counts the working ones under every chat above them', () => {
    const counts = runningSubagentCounts([
      chat({ id: 'root' }),
      chat({ id: 'a', parentId: 'root', status: 'working' }),
      chat({ id: 'b', parentId: 'a', status: 'working' }),
      chat({ id: 'done', parentId: 'root', status: 'done' }),
      // Those that wait, or need the reader, are not at work.
      chat({
        id: 'held',
        parentId: 'root',
        status: 'working',
        needsYou: 'approval',
      }),
      chat({
        id: 'parked',
        parentId: 'root',
        status: 'working',
        statusReason: 'waiting for pending calls',
      }),
      // A cycle ends instead of looping.
      chat({ id: 'x', parentId: 'y', status: 'working' }),
      chat({ id: 'y', parentId: 'x' }),
    ])
    expect(Object.fromEntries(counts)).toEqual({ root: 2, a: 1, y: 1 })
  })
})

describe('the harnesses the rows can draw', () => {
  const two = {
    default: 'iii',
    harnesses: [BUILT_IN_HARNESS, { ...BUILT_IN_HARNESS, id: 'agent' }],
  }
  const entries = (...chats: Conversation[]) => [
    ...sidebarProviderEntries(two, usedHarnessIds(chats)).keys(),
  ]

  it('are none while iii runs every chat, whatever else is installed', () => {
    expect(entries(chat(), chat())).toEqual([])
    expect(sidebarProviderEntries(undefined, ['agent']).size).toBe(0)
  })

  it('are the ones chats run on or ran on, listed or not', () => {
    expect(entries(chat(), chat({ harness: 'agent' }))).toEqual([
      'agent',
      'iii',
    ])
    expect(entries(chat({ earlierHarnesses: ['gone', 'iii'] }))).toEqual([
      'gone',
      'iii',
    ])
  })
})

describe('conversationRowView', () => {
  const acme: ChatProject = {
    id: 'prj_acme',
    name: 'acme-web',
    color: 'teal',
    folders: ['/home/u/acme'],
    created_at_ms: 0,
    updated_at_ms: 0,
  }
  const context: ConversationRowContext = {
    rows: 'detailed',
    layout: DEFAULT_SIDEBAR_ROW_LAYOUT,
    projects: [acme],
    defaultFolder: '/home/u/stack',
    providers: new Map([['iii', BUILT_IN_HARNESS]]),
    touch: false,
  }
  const root = {
    group: {},
    underProject: false,
    depth: 0,
    runningSubagentCount: 0,
  }
  const view = (
    extra: Partial<Conversation> = {},
    place: Partial<typeof root> & { group?: { archived?: boolean } } = {},
    rows: ConversationRowContext['rows'] = 'detailed',
  ) =>
    conversationRowView(
      chat(extra),
      { ...root, ...place },
      { ...context, rows },
    )

  /** In a list that knows no harness. */
  const unnamed = (place: Partial<typeof root> = {}) =>
    conversationRowView(
      chat(),
      { ...root, ...place },
      { ...context, providers: new Map() },
    )

  it('names the harness where the row names no project, else the model', () => {
    expect(view().harnessName).toBe(BUILT_IN_HARNESS.name)
    expect(view({ projectId: 'prj_acme' }).harnessName).toBeUndefined()
    // The project's header names that one already.
    const inAcme = { projectId: 'prj_acme' }
    expect(view(inAcme, { underProject: true }).harnessName).toBe(
      BUILT_IN_HARNESS.name,
    )
    expect(view({}, { group: { archived: true } }).harnessName).toBeUndefined()
    expect(view({}, {}, 'compact').harnessName).toBeUndefined()
    expect(unnamed().harnessName).toBe('iii')
    const model = 'anthropic::claude-opus-5-6'
    const alone = conversationRowView(chat({ model }), root, {
      ...context,
      providers: new Map(),
    })
    expect(alone.harnessName).toMatch(/opus/i)
    expect(draftRowView(chat({ draft: true }), context).modelLabel).toBe('iii')
  })

  it('names the group only when its own heading is absent', () => {
    const group = (id: string) => ({ id, name: id, position: 1, revision: 1 })
    const trip = chat({ chatGroup: group('trip') })
    const views = conversationRowViews(context)
    const beneath = (heading?: string) =>
      views(trip, {
        ...root,
        group: { chatGroup: heading ? group(heading) : undefined },
      }).groupName
    // One chat moves between sections without changing its object identity.
    expect(beneath('trip')).toBeUndefined()
    expect(beneath()).toBe('trip')
    expect(beneath('work')).toBe('trip')
    expect(beneath('trip')).toBeUndefined()
    expect(view().groupName).toBeUndefined()
  })

  it('draws an unsent chat as a card with a name on it', () => {
    const draft = (
      extra: Partial<Conversation> = {},
      more: Partial<ConversationRowContext> = {},
    ) => draftRowView(chat({ draft: true, ...extra }), { ...context, ...more })
    const providers = new Map()
    expect(draft()).toMatchObject({
      harness: BUILT_IN_HARNESS,
      compact: false,
      height: 64,
    })
    const inAcme = draft({ projectId: 'prj_acme' })
    expect(inAcme).toMatchObject({ compact: false, height: 64 })
    expect(inAcme.harness).toBeUndefined()
    expect(draft({}, { providers })).toMatchObject({
      harness: undefined,
      compact: false,
      height: 64,
    })
    const model = 'anthropic::claude-opus-5-6'
    expect(draft({ model }, { providers }).modelLabel).toMatch(/opus/i)
    expect(draft({}, { rows: 'compact' })).toMatchObject({
      compact: true,
      height: 36,
    })
    const layout = {
      ...DEFAULT_SIDEBAR_ROW_LAYOUT,
      keepLines: ['middle', 'bottom'],
    } as ConversationRowContext['layout']
    expect(draft({}, { providers, layout })).toMatchObject({
      compact: false,
      height: 82,
    })
  })

  it('picks T3’s row for where the chat stands', () => {
    expect(view({ workingDir: '/home/u/x' }).variant).toBe('card')
    expect(view().variant).toBe('card')
    // No harness to name either.
    expect(unnamed().variant).toBe('card')
    expect(view({}, { underProject: true }).variant).toBe('card')
    const archived = { group: { archived: true } }
    expect(view({}, archived).variant).toBe('slim')
    // An archived project's chats too, indented under its header.
    expect(view({}, { ...archived, underProject: true }).variant).toBe('folder')
    expect(view({}, { depth: 1 }).variant).toBe('folder')
    expect(view({}, {}, 'compact').variant).toBe('folder')
  })

  it('names the chat project, else a folder of the chat’s own', () => {
    expect(view({ projectId: 'prj_acme' }).project).toEqual({
      name: 'acme-web',
      color: 'teal',
      chatProject: acme,
    })
    // The folder too, for the hover card: it may be a worktree of its own.
    expect(
      view({ projectId: 'prj_acme', workingDir: '/home/u/acme-2/' }).project,
    ).toEqual({
      name: 'acme-web',
      color: 'teal',
      path: '/home/u/acme-2',
      chatProject: acme,
    })
    expect(view({ workingDir: '/home/u/scratch/' }).project).toEqual({
      name: 'scratch',
      path: '/home/u/scratch',
    })
    expect(view({ workingDir: '/home/u/stack' }).project).toBeNull()
    expect(view().project).toBeNull()
  })

  it('knows the height the row will have', () => {
    const busy = { runningSubagentCount: 2 }
    const inAcme = { projectId: 'prj_acme' }
    expect(conversationRowHeight(chat(inAcme), view(inAcme))).toBe(64)
    // Two sub-agents at work open the bottom line.
    expect(conversationRowHeight(chat(inAcme), view(inAcme, busy))).toBe(82)
    // The same with its harness for a project.
    expect(conversationRowHeight(chat(), view())).toBe(64)
    expect(conversationRowHeight(chat(), view({}, busy))).toBe(82)
    // And with its model for either.
    expect(conversationRowHeight(chat(), unnamed())).toBe(64)
    expect(conversationRowHeight(chat(), unnamed(busy))).toBe(82)
    expect(conversationRowHeight(chat(), view({}, busy, 'compact'))).toBe(36)
    // So does a linked pull request.
    const linked = { ...view(), badges: { pullRequests: '12' } }
    expect(conversationRowHeight(chat(), linked)).toBe(82)
    const { badges } = linked
    expect(conversationRowHeight(chat(), { ...unnamed(), badges })).toBe(82)
  })

  it('names the model as the catalog does', () => {
    const [seen, unseen] = ['sonnet-5-6', 'other-1'].map((model) => ({
      model: `anthropic::claude-${model}`,
    }))
    const names = [chat(seen), chat(unseen)].map(
      (c) =>
        conversationRowView(
          c,
          { group: {}, underProject: false, depth: 0, runningSubagentCount: 0 },
          {
            ...COMPACT_ROW_VIEW,
            rows: 'detailed',
            models: [{ id: seen.model, label: 'Claude Sonnet 5.6' }],
          },
        ).modelLabel,
    )
    expect(names).toEqual(['Sonnet 5.6', 'Other 1'])
  })
})
