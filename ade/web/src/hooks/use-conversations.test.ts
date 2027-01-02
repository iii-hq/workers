import { briefOf } from '@iii-dev/console-ui/result-brief'
import { describe, expect, it, vi } from 'vitest'
import {
  DEFAULT_SYSTEM_PROMPT_STATE,
  skillSelectionForSend,
  toSelection,
} from '@/components/chat/system-prompt-selection'
import { shouldRingCompletionBell } from '@/lib/completion-bell'
import { chatMentionViews } from '@/lib/mentions/live-views'
import {
  applyEntryUpsert,
  transcriptToMessages,
} from '@/lib/sessions/entry-mapper'
import { parentSessionIdOf } from '@/lib/sessions/parent'
import type {
  MetaUpdatedEvent,
  SessionMeta,
  StatusChangedEvent,
  TranscriptItem,
} from '@/lib/sessions/types'
import type { Conversation, FunctionCallMessage, Message } from '@/types/chat'
import {
  appendMessageToConversation,
  applyArchiveEvent,
  applyArchiveRead,
  applyCatalogModelFallback,
  applyConversationMetadataEvent,
  applyConversationMetadataPatch,
  applyConversationStatusEvent,
  archiveReadBegins,
  blankDraft,
  bumpSessionWatchEpoch,
  CONSOLE_METADATA_KEYS,
  cancelHydrationRunsForSessions,
  completeFailedHydration,
  completePreSendMetaUpdate,
  conversationBeforeQueuedCompletion,
  draftSaveIsRedundant,
  emptyArchiveKnowledge,
  emptyConversation,
  type HydrationRun,
  type HydrationUpsert,
  harnessStartingModel,
  inArchivedTree,
  isArchivedMetadata,
  markBackgroundedStale,
  markDurableStarted,
  markUnwatchedStale,
  mergeConversationMeta,
  mergeHydratedConversation,
  mergeHydratedTranscript,
  mergeSessionListSnapshot,
  metadataFor,
  metadataForWrite,
  metasInTree,
  missingGenerationForDirectoryRefresh,
  nextRevalidationBatch,
  pendingCompletionBellAfterStatus,
  preSendMetaUpdate,
  readArchivedAncestry,
  reconcileListedArchives,
  rehydrateTranscript,
  rememberParentLink,
  resolveActiveConversationId,
  revalidationCandidates,
  shouldAcceptReconnectDirectoryRow,
  shouldQueueCompletionBell,
  shouldReplayQueuedCompletion,
  startingModel,
  visibleConversations,
  withoutUnsentMessage,
  withServerUpdatedAt,
} from './use-conversations'

function conversation(overrides: Partial<Conversation>): Conversation {
  return {
    id: 'console-1',
    title: 'old session',
    model: 'provider::removed-model',
    messages: [],
    status: 'done',
    hydrated: false,
    createdAt: 1_000,
    updatedAt: 2_000,
    ...overrides,
  }
}

function sessionMeta(overrides: Partial<SessionMeta>): SessionMeta {
  return {
    session_id: 'console-1',
    title: 'server title',
    description: '',
    status: 'idle',
    metadata: {},
    created_at: 1_000,
    updated_at: 2_000,
    message_count: 0,
    ...overrides,
  }
}

describe('prefilled chat draft', () => {
  it('starts a separate unsent conversation with editable text', () => {
    const previous = emptyConversation(null, 'medium')
    const next = emptyConversation(null, 'medium', {
      text: 'Investigate execution 123',
      title: 'Execution investigation',
    })

    expect(next.id).not.toBe(previous.id)
    expect(previous.draftText).toBeUndefined()
    expect(next).toMatchObject({
      title: 'Execution investigation',
      titleManual: true,
      draftText: 'Investigate execution 123',
      draft: true,
      messages: [],
    })
  })
})

describe('applyCatalogModelFallback', () => {
  it('preserves activity timestamps when replacing stale draft model ids', () => {
    const fallback = 'provider::current-model'
    const sessions = [
      conversation({
        id: 'draft-stale-model',
        model: 'provider::removed-model',
        draft: true,
        updatedAt: 2_000,
      }),
      conversation({
        id: 'draft-missing-model',
        model: null,
        draft: true,
        updatedAt: 3_000,
      }),
    ]

    const next = applyCatalogModelFallback(
      sessions,
      new Set([fallback]),
      fallback,
    )

    expect(next.map((c) => c.model)).toEqual([fallback, fallback])
    expect(next.map((c) => c.updatedAt)).toEqual([2_000, 3_000])
  })

  it('keeps a sent chat on its model while its provider is missing from the catalog', () => {
    // The Codex provider restarts mid-turn: its models leave the catalog for
    // a moment. The chat must not move to Anthropic for its next turn.
    const codex = 'openai-codex::codex/gpt-6.3-astra'
    const anthropic = 'anthropic::claude-sonnet-5-5'
    const sessions = [conversation({ id: 'sent', model: codex, draft: false })]

    const next = applyCatalogModelFallback(
      sessions,
      new Set([anthropic]),
      anthropic,
      null,
      anthropic,
    )

    expect(next).toBe(sessions)
    expect(next[0].model).toBe(codex)
  })

  it('keeps a draft on a model its provider offered before it restarted', () => {
    // The person picked Codex in a new chat; Codex restarts. The draft must
    // not hop to Anthropic and back while it is away.
    const codex = 'openai-codex::gpt-5.5'
    const anthropic = 'anthropic::claude-sonnet-5-5'
    const sessions = [conversation({ id: 'draft', model: codex, draft: true })]

    const next = applyCatalogModelFallback(
      sessions,
      new Set([anthropic]),
      anthropic,
      null,
      anthropic,
      new Set([codex]),
    )

    expect(next).toBe(sessions)
    expect(next[0].model).toBe(codex)
  })

  it('brings a draft seated on a fallback back to the saved pick', () => {
    // The saved pick is Codex; the first read had only Anthropic, so the
    // page seated the draft there. Now only Codex is offered: the draft
    // returns to it (only the person's own pick is held through a restart).
    const codex = 'openai-codex::gpt-5.5'
    const anthropic = 'anthropic::claude-sonnet-5-5'
    const sessions = [
      conversation({ id: 'draft', model: anthropic, draft: true }),
    ]

    const next = applyCatalogModelFallback(
      sessions,
      new Set([codex]),
      codex,
      null,
      codex,
      new Set(),
    )

    expect(next[0].model).toBe(codex)
  })

  it('moves an untouched draft off the interim catalog pick once the provider default is known', () => {
    const interim = 'provider::aaa-first-key'
    const preferred = 'provider::sonnet'
    const valid = new Set([interim, preferred])
    const sessions = [
      conversation({ id: 'fresh-draft', model: interim, draft: true }),
      conversation({
        id: 'typed-draft',
        model: interim,
        draft: true,
        messages: [{ id: 'm1', role: 'user', content: 'hi' } as never],
      }),
      conversation({ id: 'session', model: interim, draft: false }),
    ]

    const next = applyCatalogModelFallback(sessions, valid, preferred, interim)

    expect(next.map((c) => c.model)).toEqual([preferred, interim, interim])
    expect(applyCatalogModelFallback(sessions, valid, preferred, null)).toBe(
      sessions,
    )
  })

  it('returns an untouched draft to the last model once its provider is offered again', () => {
    const anthropic = 'anthropic::claude-opus'
    const claudeCode = 'claude-code::opus'
    const sessions = [
      // Seated on the provider default while the last model was still loading.
      conversation({ id: 'fresh-draft', model: anthropic, draft: true }),
      conversation({
        id: 'typed-draft',
        model: anthropic,
        draft: true,
        messages: [{ id: 'm1', role: 'user', content: 'hi' } as never],
      }),
      conversation({ id: 'session', model: anthropic, draft: false }),
    ]
    const valid = new Set([anthropic, claudeCode])

    const next = applyCatalogModelFallback(
      sessions,
      valid,
      anthropic,
      null,
      claudeCode,
    )

    expect(next.map((c) => c.model)).toEqual([claudeCode, anthropic, anthropic])
    // Still missing from the catalog: the draft stays where it is.
    expect(
      applyCatalogModelFallback(
        sessions,
        new Set([anthropic]),
        anthropic,
        null,
        claudeCode,
      ),
    ).toBe(sessions)
  })

  it('never invents a model for a discovered session (sub-agents)', () => {
    const fallback = 'provider::current-model'
    const sessions = [
      conversation({
        id: 'summarizer-k7m2x',
        model: null,
        updatedAt: 3_000,
      }),
    ]

    const next = applyCatalogModelFallback(
      sessions,
      new Set([fallback]),
      fallback,
    )

    // The chat view derives the display model from the transcript instead.
    expect(next[0].model).toBeNull()
    expect(next).toBe(sessions)
  })

  it('never fills an iii model into a chat on another harness', () => {
    const fallback = 'provider::current-model'
    const foreign = [
      conversation({ id: 'switched', harness: 'claude-code', model: null }),
      conversation({ id: 'acp', harness: 'codex', model: 'codex::gpt-5.5' }),
      conversation({
        id: 'acp-draft',
        harness: 'codex',
        model: null,
        draft: true,
      }),
    ]
    expect(
      applyCatalogModelFallback(
        foreign,
        new Set([fallback]),
        fallback,
        null,
        fallback,
      ),
    ).toBe(foreign)
    // An iii draft still moves off a model the catalogue lost.
    const iii = [conversation({ id: 'iii', harness: 'iii', draft: true })]
    expect(
      applyCatalogModelFallback(iii, new Set([fallback]), fallback)[0].model,
    ).toBe(fallback)
  })

  it('never replaces an agent profile model that left the live catalog', () => {
    const profileModel = 'openai-codex::codex/gpt-retired'
    const sessions = [
      conversation({
        model: profileModel,
        agentProfile: {
          id: 'reviewer',
          name: 'Reviewer',
          model: profileModel,
        },
      }),
    ]

    const next = applyCatalogModelFallback(
      sessions,
      new Set(['provider::current-model']),
      'provider::current-model',
    )

    expect(next).toBe(sessions)
    expect(next[0].model).toBe(profileModel)
  })
})

describe('draftSaveIsRedundant', () => {
  it('skips a save the server already holds and never a first list', () => {
    // Nothing saved yet: everything goes.
    expect(draftSaveIsRedundant(undefined, { id: 'c', text: '' })).toBe(false)
    // Same text, text-only save: the server's list is untouched either way.
    expect(
      draftSaveIsRedundant(
        { text: 'a', attachmentIds: ['x'] },
        { id: 'c', text: 'a' },
      ),
    ).toBe(true)
    // The list has never been sent: even an empty one must go (post-send
    // clear of a session whose chips were parked by another tab).
    expect(
      draftSaveIsRedundant(
        { text: '' },
        { id: 'c', text: '', attachmentIds: [] },
      ),
    ).toBe(false)
    // Same text and same list, in order.
    expect(
      draftSaveIsRedundant(
        { text: 'a', attachmentIds: ['x', 'y'] },
        { id: 'c', text: 'a', attachmentIds: ['x', 'y'] },
      ),
    ).toBe(true)
    expect(
      draftSaveIsRedundant(
        { text: 'a', attachmentIds: ['x', 'y'] },
        { id: 'c', text: 'a', attachmentIds: ['y', 'x'] },
      ),
    ).toBe(false)
    // Text changed: goes regardless of the list.
    expect(
      draftSaveIsRedundant(
        { text: 'a', attachmentIds: [] },
        { id: 'c', text: 'b', attachmentIds: [] },
      ),
    ).toBe(false)
  })
})

describe('mergeConversationMeta', () => {
  it('marks a session whose harness comes only from the legacy agent field', () => {
    expect(
      mergeConversationMeta(
        undefined,
        sessionMeta({ metadata: { agent: 'claude-code' } }),
      ).legacyHarness,
    ).toBe(true)
    expect(
      mergeConversationMeta(
        undefined,
        sessionMeta({
          harness: 'claude-code',
          metadata: { agent: 'claude-code' },
        }),
      ).legacyHarness,
    ).toBeUndefined()
    expect(
      mergeConversationMeta(undefined, sessionMeta({})).legacyHarness,
    ).toBeUndefined()
  })

  it('reads the harnesses that ran a session before', () => {
    const next = mergeConversationMeta(
      undefined,
      sessionMeta({
        harness: 'claude-code',
        earlier_harnesses: [{ harness: 'codex', message_count: 2 }],
      }),
    )
    expect(next.earlierHarnesses).toEqual(['codex'])
    // A session-manager without the field.
    expect(
      mergeConversationMeta(undefined, sessionMeta({ harness: 'codex' }))
        .earlierHarnesses,
    ).toBeUndefined()
  })

  it('keeps the earlier harnesses of a newer event over an older list row', () => {
    const existing = conversation({
      harness: 'claude-code',
      earlierHarnesses: ['codex'],
      serverMetadataUpdatedAt: 5_000,
    })
    expect(
      mergeConversationMeta(
        existing,
        sessionMeta({ harness: 'codex', updated_at: 3_000 }),
      ),
    ).toMatchObject({ harness: 'claude-code', earlierHarnesses: ['codex'] })
  })

  it('restores the parked composer draft from SessionMeta.draft', () => {
    const next = mergeConversationMeta(
      undefined,
      sessionMeta({ draft: 'half-typed thought' }),
    )
    expect(next.draftText).toBe('half-typed thought')

    // Absent / empty server drafts map to "nothing to restore".
    expect(mergeConversationMeta(undefined, sessionMeta({})).draftText).toBe(
      undefined,
    )
    expect(
      mergeConversationMeta(undefined, sessionMeta({ draft: '' })).draftText,
    ).toBe(undefined)
  })

  /* The chips take the same route as the text: parked server-side, restored
     as chips that know their server id (no bytes — ChatView fetches those). */
  it('restores parked draft attachments as chips with their attachmentId', () => {
    const parked = {
      attachment_id: 'a_shot',
      session_id: 'console-1',
      name: 'shot.png',
      mime: 'image/png',
      size: 42,
      sha256: 'deadbeef',
      created_at: 1,
    }
    const next = mergeConversationMeta(
      undefined,
      sessionMeta({ draft: 'see attached', draft_attachments: [parked] }),
    )
    expect(next.draftAttachments).toEqual([
      {
        id: 'a_shot',
        name: 'shot.png',
        size: 42,
        type: 'image/png',
        attachmentId: 'a_shot',
      },
    ])
    expect(
      mergeConversationMeta(undefined, sessionMeta({})).draftAttachments,
    ).toBeUndefined()

    // A directory refresh names the same attachment again: the chip this tab
    // already hydrated (bytes, thumbnail) is kept rather than rebuilt bare.
    const hydrated = {
      ...next.draftAttachments?.[0],
      file: new File(['x'], 'shot.png', { type: 'image/png' }),
      dataUrl: 'data:image/png;base64,x',
    } as NonNullable<Conversation['draftAttachments']>[number]
    const refreshed = mergeConversationMeta(
      { ...next, draftAttachments: [hydrated], hydrated: true },
      sessionMeta({ draft_attachments: [parked], updated_at: 3_000 }),
    )
    expect(refreshed.draftAttachments?.[0]).toBe(hydrated)
  })

  it('restores the session thinking level and defaults older sessions', () => {
    expect(
      mergeConversationMeta(
        undefined,
        sessionMeta({ metadata: { thinking_level: 'xhigh' } }),
      ).thinkingLevel,
    ).toBe('xhigh')
    expect(
      mergeConversationMeta(undefined, sessionMeta({})).thinkingLevel,
    ).toBe('default')
  })

  it('repairs a stale idle row from authoritative session metadata', () => {
    const existing = conversation({
      status: 'idle',
      messages: [
        {
          id: 'm1',
          role: 'user',
          content: 'run it',
          createdAt: 1_500,
        },
      ],
      hydrated: true,
      updatedAt: 1_500,
    })

    const next = mergeConversationMeta(
      existing,
      sessionMeta({
        status: 'working',
        updated_at: 4_000,
        metadata: {
          model: 'provider::current-model',
          parent_session_id: 'console-parent',
          depth: 1,
        },
      }),
    )

    expect(next.status).toBe('working')
    expect(next.updatedAt).toBe(4_000)
    expect(next.parentId).toBe('console-parent')
    expect(next.messages).toBe(existing.messages)
    expect(next.hierarchyResolved).toBe(true)
    expect(next.hydrated).toBe(true)
  })

  it('does not downgrade or migrate a started session from a stale zero-count snapshot', () => {
    const next = mergeConversationMeta(
      conversation({ started: true, hydrated: true }),
      sessionMeta({
        message_count: 0,
        metadata: {
          system_prompt: {
            choice: 'default',
            strategy: 'enrich',
            addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
          },
        },
      }),
    )

    expect(next.started).toBe(true)
    expect(next.skills).toBeUndefined()
    expect(next.systemPrompt?.addons).toEqual([
      { kind: 'skill', name: 'review', body: 'legacy body' },
    ])
  })

  it('does not regress a newer directory event with an older metadata read', () => {
    const existing = conversation({
      status: 'done',
      statusReason: 'stopped',
      serverMetaUpdatedAt: 4_000,
      serverMetadataUpdatedAt: 4_000,
      serverStatusUpdatedAt: 4_000,
      updatedAt: 4_000,
    })

    const next = mergeConversationMeta(
      existing,
      sessionMeta({
        status: 'working',
        status_reason: 'waiting for model',
        updated_at: 3_000,
      }),
    )

    expect(next.status).toBe('done')
    expect(next.statusReason).toBe('stopped')
    expect(next.title).toBe(existing.title)
  })

  it('merges a full snapshot independently across metadata and status clocks', () => {
    const existing = conversation({
      title: 'Old name',
      status: 'done',
      statusReason: 'stopped',
      serverMetaUpdatedAt: 200,
      serverMetadataUpdatedAt: 100,
      serverStatusUpdatedAt: 200,
      updatedAt: 200,
    })

    const next = mergeConversationMeta(
      existing,
      sessionMeta({
        title: 'Frontend',
        status: 'working',
        updated_at: 150,
        metadata: {
          subagent_display: {
            name: 'Frontend',
            icon: 'code',
            color: 'blue',
          },
        },
      }),
    )

    expect(next.title).toBe('Frontend')
    expect(next.subagentAppearance?.name).toBe('Frontend')
    expect(next.serverMetadataUpdatedAt).toBe(150)
    expect(next.status).toBe('done')
    expect(next.statusReason).toBe('stopped')
    expect(next.serverStatusUpdatedAt).toBe(200)
    expect(next.updatedAt).toBe(200)
  })

  it('maps metadata.spawned_by to the sidebar origin discriminant', () => {
    const spawned = (v: unknown) =>
      mergeConversationMeta(
        undefined,
        sessionMeta({
          metadata: { parent_session_id: 'console-parent', spawned_by: v },
        }),
      ).spawnedBy
    expect(spawned('observer')).toBe('observer')
    // Sessions written before 0.26 name an observer's reaction `trigger`.
    expect(spawned('trigger')).toBe('observer')
    expect(spawned('agent')).toBe('agent')
    // Unknown/absent values (pre-stamp sessions) stay undefined.
    expect(spawned('something-else')).toBeUndefined()
    expect(spawned(undefined)).toBeUndefined()
  })

  it('preserves the parent function call used to open a spawned child', () => {
    const next = mergeConversationMeta(
      undefined,
      sessionMeta({
        metadata: {
          parent_session_id: 'console-parent',
          function_call_id: 'call-spawn-1',
          spawned_by: 'agent',
        },
      }),
    )

    expect(next.parentId).toBe('console-parent')
    expect(next.parentFunctionCallId).toBe('call-spawn-1')
    expect(next.hierarchyResolved).toBe(true)
  })

  it('retains raw harness metadata for subsequent whole-object writes', () => {
    const metadata = {
      surface: 'harness',
      parent_session_id: 'console-parent',
      function_call_id: 'call-spawn-1',
      spawned_by: 'agent',
      depth: 2,
      subagent_display: {
        name: '  Frontend  ',
        icon: 'code',
        color: 'purple',
      },
      harness_private: { attempt: 3 },
    }

    const next = mergeConversationMeta(undefined, sessionMeta({ metadata }))

    expect(next.sessionMetadata).toBe(metadata)
    expect(next.subagentAppearance).toEqual({
      name: 'Frontend',
      icon: 'code',
      color: 'purple',
    })
    expect(next.parentId).toBe('console-parent')
    expect(next.parentFunctionCallId).toBe('call-spawn-1')
  })
})

describe('unordered directory events', () => {
  const metadataEvent = (
    timestamp: number,
    name: string,
  ): MetaUpdatedEvent => ({
    session_id: 'console-1',
    title: name,
    description: '',
    metadata: {
      parent_session_id: 'root',
      subagent_display: { name, icon: 'code', color: 'blue' },
    },
    timestamp,
  })
  const statusEvent = (
    timestamp: number,
    status: StatusChangedEvent['status'],
  ): StatusChangedEvent => ({
    session_id: 'console-1',
    status,
    previous_status: status === 'done' ? 'working' : 'idle',
    ...(status === 'done' ? { status_reason: 'stopped' } : {}),
    timestamp,
  })

  it('does not turn a terminal child active when an older status arrives last', () => {
    const done = applyConversationStatusEvent(
      conversation({ status: 'working', serverStatusUpdatedAt: 2_000 }),
      statusEvent(4_000, 'done'),
    )
    const stale = applyConversationStatusEvent(
      done,
      statusEvent(3_000, 'working'),
    )

    expect(stale).toBe(done)
    expect(stale.status).toBe('done')
    expect(stale.statusReason).toBe('stopped')
  })

  it('keeps when the work began, on this clock, across phases and list reads, not across turns', () => {
    // The engine's clock (the events' times) is far from the browser's.
    const clock = vi.spyOn(Date, 'now').mockReturnValue(90_000)
    const started = applyConversationStatusEvent(
      conversation({ status: 'idle' }),
      statusEvent(3_000, 'working'),
    )
    expect(started.statusSince?.since).toBe(90_000)
    clock.mockReturnValue(95_000)
    const phase = applyConversationStatusEvent(started, {
      ...statusEvent(4_000, 'working'),
      previous_status: 'working',
      status_reason: 'running tools',
    })
    expect(phase.statusSince?.since).toBe(90_000)
    const read = mergeConversationMeta(
      phase,
      sessionMeta({ status: 'working', updated_at: 5_000 }),
    )
    expect(read.statusSince?.since).toBe(90_000)
    const done = applyConversationStatusEvent(read, statusEvent(6_000, 'done'))
    expect(done.statusSince).toMatchObject({ status: 'done', since: 95_000 })
    clock.mockRestore()
  })

  it('does not roll back a newer sub-agent name, icon, or color', () => {
    const newest = applyConversationMetadataEvent(
      conversation({ serverMetadataUpdatedAt: 2_000 }),
      metadataEvent(4_000, 'Frontend'),
    )
    const stale = applyConversationMetadataEvent(
      newest,
      metadataEvent(3_000, 'Explorer'),
    )

    expect(stale).toBe(newest)
    expect(stale.subagentAppearance).toEqual({
      name: 'Frontend',
      icon: 'code',
      color: 'blue',
    })
  })

  it('drops a title that was cleared, also where the chat is mentioned', () => {
    const listed = mergeConversationMeta(
      undefined,
      sessionMeta({ title: 'Fix login bug', updated_at: 2_000 }),
    )
    const cleared = applyConversationMetadataEvent(
      listed,
      metadataEvent(3_000, ''),
    )
    // As after a reload.
    expect(cleared.title).toBe('console-1')
    expect(chatMentionViews([cleared]).get('console-1')?.label).toBe(
      'Untitled session',
    )
    // A title that happens to be the id is a title, once it is stored.
    const same = applyConversationMetadataEvent(
      listed,
      metadataEvent(3_000, 'console-1'),
    )
    expect(chatMentionViews([same]).get('console-1')?.label).toBe('console-1')
    // What the person writes next may name it again, and stays until stored.
    const named = applyConversationMetadataEvent(
      { ...cleared, title: 'Add a test' },
      metadataEvent(4_000, ''),
    )
    expect(named.title).toBe('Add a test')
  })

  it('keeps the title of a new chat until the server has one', () => {
    const fresh = conversation({ title: 'Fix login bug', titleManual: true })
    const event = applyConversationMetadataEvent(
      fresh,
      metadataEvent(3_000, ''),
    )
    expect(event).toMatchObject({ title: 'Fix login bug', titleManual: true })
  })

  it('orders status and metadata independently because their payloads are partial', () => {
    const renamed = applyConversationMetadataEvent(
      conversation({
        status: 'working',
        serverMetadataUpdatedAt: 2_000,
        serverStatusUpdatedAt: 2_000,
      }),
      metadataEvent(5_000, 'Reviewer'),
    )
    const completed = applyConversationStatusEvent(
      renamed,
      statusEvent(4_000, 'done'),
    )

    expect(completed.status).toBe('done')
    expect(completed.subagentAppearance?.name).toBe('Reviewer')
    // The status change touched updated_at; the metadata event says nothing
    // about it (touch: false keeps it).
    expect(completed.updatedAt).toBe(4_000)
  })

  it('takes the failure of a turn at its limit, and drops it with the next status', () => {
    const limited = applyConversationStatusEvent(conversation({}), {
      ...statusEvent(4_000, 'error'),
      status_reason: 'limit reached',
      status_failure: { code: 'llm.usage_limit', resets_at_ms: 9 },
    })
    expect(limited.statusFailure).toEqual({
      code: 'llm.usage_limit',
      resetsAtMs: 9,
    })
    expect(
      applyConversationStatusEvent(limited, statusEvent(5_000, 'working'))
        .statusFailure,
    ).toBeUndefined()
    // A list row older than the event does not bring back "Failed".
    expect(
      mergeConversationMeta(
        limited,
        sessionMeta({ status: 'error', updated_at: 3_000 }),
      ).statusFailure,
    ).toEqual(limited.statusFailure)
    expect(
      mergeConversationMeta(
        undefined,
        sessionMeta({
          status: 'error',
          status_failure: { code: 'llm.usage_limit' },
        }),
      ).statusFailure,
    ).toEqual({ code: 'llm.usage_limit' })
  })

  it("keeps the conversation's time on a metadata event (D50)", () => {
    const before = conversation({ serverMetadataUpdatedAt: 2_000 })
    const moved = applyConversationMetadataEvent(
      before,
      metadataEvent(9_000, 'Explorer'),
    )
    expect(moved.subagentAppearance?.name).toBe('Explorer')
    expect(moved.updatedAt).toBe(before.updatedAt)
  })

  it("moves the time only forward, to the session's updated_at", () => {
    const before = conversation({ updatedAt: 3_000 })
    expect(withServerUpdatedAt(before, { updated_at: 3_000 })).toBe(before)
    expect(withServerUpdatedAt(before, { updated_at: 2_000 })).toBe(before)
    expect(withServerUpdatedAt(before, { updated_at: 7_000 }).updatedAt).toBe(
      7_000,
    )
  })

  it('keeps pending skill edits while applying newer sub-agent metadata', () => {
    const candidate = applyConversationMetadataPatch(
      mergeConversationMeta(
        undefined,
        sessionMeta({
          metadata: {
            parent_session_id: 'root',
            system_prompt: {
              choice: 'default',
              strategy: 'enrich',
              addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
            },
          },
        }),
      ),
      { skills: ['release'] },
      2_500,
    )
    const metadata = {
      parent_session_id: 'root',
      skills: ['stale'],
      subagent_display: { name: 'Reviewer', icon: 'review', color: 'purple' },
    }

    const next = applyConversationMetadataEvent(candidate, {
      session_id: 'console-1',
      title: 'Reviewer',
      description: '',
      metadata,
      timestamp: 3_000,
    })

    expect(next.skills).toEqual(['release'])
    expect(next.legacySkillMigration?.state).toBe('candidate')
    expect(next.sessionMetadata).toBe(metadata)
    expect(next.subagentAppearance).toEqual({
      name: 'Reviewer',
      icon: 'review',
      color: 'purple',
    })
    expect(next.serverMetadataUpdatedAt).toBe(3_000)
  })
})

describe('a harness switch made in another tab', () => {
  const metaEvent = (
    timestamp: number,
    harness?: string,
  ): MetaUpdatedEvent => ({
    session_id: 'console-1',
    title: 'old session',
    description: '',
    metadata: {},
    timestamp,
    ...(harness ? { harness } : {}),
  })

  it('follows the new harness and drops the old model', () => {
    const before = conversation({
      harness: 'codex',
      model: 'codex::gpt-5.5',
      thinkingLevel: 'high',
      speed: 'fast',
      serverMetadataUpdatedAt: 2_000,
    })
    expect(
      applyConversationMetadataEvent(before, metaEvent(3_000, 'claude-code')),
    ).toMatchObject({
      harness: 'claude-code',
      model: null,
      thinkingLevel: 'default',
      speed: 'standard',
    })
  })

  it('keeps the model when the event names the harness it holds (a tab that already switched), or none', () => {
    const acp = conversation({
      harness: 'claude-code',
      model: 'claude-code::one',
      serverMetadataUpdatedAt: 2_000,
    })
    expect(
      applyConversationMetadataEvent(acp, metaEvent(3_000, 'claude-code'))
        .model,
    ).toBe('claude-code::one')
    expect(applyConversationMetadataEvent(acp, metaEvent(3_000))).toMatchObject(
      {
        harness: 'claude-code',
        model: 'claude-code::one',
      },
    )
    // An iii chat stores no harness; an event naming iii is no change.
    const iii = conversation({
      model: 'provider::m',
      serverMetadataUpdatedAt: 2_000,
    })
    expect(
      applyConversationMetadataEvent(iii, metaEvent(3_000, 'iii')).model,
    ).toBe('provider::m')
  })

  it('takes the earlier harnesses with it, and keeps them when an event has none', () => {
    const before = conversation({
      harness: 'codex',
      serverMetadataUpdatedAt: 2_000,
    })
    const switched = applyConversationMetadataEvent(before, {
      ...metaEvent(3_000, 'claude-code'),
      earlier_harnesses: [{ harness: 'codex', message_count: 2 }],
    })
    expect(switched.earlierHarnesses).toEqual(['codex'])
    expect(
      applyConversationMetadataEvent(switched, metaEvent(4_000, 'claude-code'))
        .earlierHarnesses,
    ).toEqual(['codex'])
  })

  it('ignores an older switch', () => {
    const before = conversation({
      harness: 'claude-code',
      serverMetadataUpdatedAt: 4_000,
    })
    expect(
      applyConversationMetadataEvent(before, metaEvent(3_000, 'codex')),
    ).toBe(before)
  })
})

describe('working directory moved by the harness', () => {
  const open = conversation({
    workingDir: '/repo',
    hydrated: true,
    started: true,
    serverMetadataUpdatedAt: 1_000,
  })
  const movedEvent = (
    fsScope: Record<string, unknown>,
    timestamp = 2_000,
  ): MetaUpdatedEvent => ({
    session_id: 'console-1',
    title: 'old session',
    description: '',
    metadata: { fs_scope: fsScope },
    timestamp,
  })

  it('re-roots the chat and leaves one moved row', () => {
    const next = applyConversationMetadataEvent(
      open,
      movedEvent({ root: '/repo.feat', moved_from: '/repo' }),
    )

    expect(next.workingDir).toBe('/repo.feat')
    expect(next.messages).toHaveLength(1)
    expect(next.messages[0]).toMatchObject({
      role: 'system',
      kind: 'working-dir',
      scope: { path: '/repo.feat', previousPath: '/repo', cause: 'moved' },
    })

    const redelivered = applyConversationMetadataEvent(
      next,
      movedEvent({ root: '/repo.feat', moved_from: '/repo' }, 3_000),
    )
    expect(redelivered.workingDir).toBe('/repo.feat')
    expect(redelivered.messages).toHaveLength(1)
  })

  it('ignores an echo without the marker and a move from another folder', () => {
    for (const fsScope of [
      { root: '/elsewhere' },
      { root: '/elsewhere', moved_from: '/other' },
      { root: '', moved_from: '/repo' },
    ]) {
      const next = applyConversationMetadataEvent(open, movedEvent(fsScope))
      expect(next.workingDir).toBe('/repo')
      expect(next.messages).toHaveLength(0)
    }
  })

  it('re-roots a chat that is not open without a row', () => {
    const next = applyConversationMetadataEvent(
      conversation({ workingDir: '/repo', hydrated: false, started: true }),
      movedEvent({ root: '/repo.feat', moved_from: '/repo' }),
    )

    expect(next.workingDir).toBe('/repo.feat')
    expect(next.messages).toHaveLength(0)
  })

  it('does not write moved_from back', () => {
    const next = applyConversationMetadataEvent(
      open,
      movedEvent({ root: '/repo.feat', moved_from: '/repo' }),
    )

    expect(metadataForWrite(next).fs_scope).toEqual({ root: '/repo.feat' })
  })

  it('follows a late earlier move only when the newer move continues it', () => {
    const late = movedEvent({ root: '/repo.one', moved_from: '/repo' }, 2_000)
    const reversed = applyConversationMetadataEvent(
      applyConversationMetadataEvent(open, {
        ...movedEvent({ root: '/repo.two', moved_from: '/repo.one' }, 3_000),
        title: 'new',
      }),
      late,
    )
    expect(reversed.workingDir).toBe('/repo.two')
    expect(reversed.title).toBe('new')

    // A console echo (no moved_from) newer than the move keeps the chat put.
    const afterEcho = applyConversationMetadataEvent(
      applyConversationMetadataEvent(
        open,
        movedEvent({ root: '/repo' }, 3_000),
      ),
      late,
    )
    expect(afterEcho.workingDir).toBe('/repo')
  })
})

describe('reconnect hydration', () => {
  it('cancels only pre-reconnect reads for sessions being refreshed', () => {
    const first = {
      cancelled: false,
      connectionEpoch: 0,
      watchEpoch: 0,
      upserts: [],
    }
    const second = {
      cancelled: false,
      connectionEpoch: 0,
      watchEpoch: 0,
      upserts: [],
    }
    const runs = new Map<string, HydrationRun>([
      ['first', first],
      ['second', second],
    ])
    const firstBuffer: HydrationUpsert[] = []
    const secondBuffer: HydrationUpsert[] = []
    const buffers = new Map<string, HydrationUpsert[]>([
      ['first', firstBuffer],
      ['second', secondBuffer],
    ])

    cancelHydrationRunsForSessions(['first'], runs, buffers)

    expect(first.cancelled).toBe(true)
    expect(runs.has('first')).toBe(false)
    expect(buffers.has('first')).toBe(false)
    expect(second.cancelled).toBe(false)
    expect(runs.get('second')).toBe(second)
    expect(buffers.get('second')).toBe(secondBuffer)
  })

  it('keeps lifecycle epochs isolated between concurrently mounted panels', () => {
    const epochs = new Map([
      ['panel-a', 1],
      ['panel-b', 1],
    ])

    bumpSessionWatchEpoch(epochs, 'panel-b')

    expect(epochs.get('panel-a')).toBe(1)
    expect(epochs.get('panel-b')).toBe(2)
  })

  it('accepts a fresh reconnect row across unrelated lookup generations', () => {
    expect(
      shouldAcceptReconnectDirectoryRow({
        currentGeneration: 2,
      }),
    ).toBe(true)
  })

  it('never lets a reconnect list override a definitive missing tombstone', () => {
    expect(
      shouldAcceptReconnectDirectoryRow({
        currentGeneration: 2,
        missingGeneration: 2,
      }),
    ).toBe(false)
  })

  it('expires a negative tombstone before a later reconnect snapshot', () => {
    const tombstone = {
      lookupGeneration: 2,
      directoryRefreshGeneration: 4,
    }

    expect(missingGenerationForDirectoryRefresh(tombstone, 4)).toBe(2)
    expect(missingGenerationForDirectoryRefresh(tombstone, 5)).toBeUndefined()
  })
})

describe('metadataFor', () => {
  it('persists a chosen speed and reads it back; standard stays off the wire', () => {
    const fast = metadataFor(conversation({ speed: 'fast' }))
    expect(fast.speed).toBe('fast')
    const restored = mergeConversationMeta(
      undefined,
      sessionMeta({ metadata: fast, message_count: 2 }),
    )
    expect(restored.speed).toBe('fast')

    const standard = metadataFor(conversation({ speed: 'standard' }))
    expect(standard).not.toHaveProperty('speed')
    // A session written before speeds existed reads as standard.
    expect(
      mergeConversationMeta(
        undefined,
        sessionMeta({ metadata: standard, message_count: 2 }),
      ).speed,
    ).toBe('standard')
    // Switching back to standard removes the key on the next write.
    expect(
      metadataFor(
        conversation({ speed: 'standard', sessionMetadata: { speed: 'fast' } }),
      ),
    ).not.toHaveProperty('speed')
    expect(CONSOLE_METADATA_KEYS).toContain('speed')
  })

  it('round-trips the frozen agent profile identity and configuration', () => {
    const agentProfile = {
      id: 'reviewer',
      name: 'Code Reviewer',
      model: 'openai-codex::codex/gpt-5.6-sol',
      reasoningEffort: 'ultra',
      icon: 'review' as const,
      color: 'purple' as const,
    }
    const metadata = metadataFor(
      conversation({
        model: agentProfile.model,
        thinkingLevel: agentProfile.reasoningEffort,
        agentProfile,
      }),
    )

    expect(metadata.agent_profile).toEqual({
      id: 'reviewer',
      name: 'Code Reviewer',
      model: 'openai-codex::codex/gpt-5.6-sol',
      reasoning_effort: 'ultra',
      icon: 'review',
      color: 'purple',
    })

    const restored = mergeConversationMeta(
      undefined,
      sessionMeta({ metadata, message_count: 2 }),
    )
    expect(restored.agentProfile).toEqual(agentProfile)
    expect(restored.model).toBe(agentProfile.model)
    expect(restored.thinkingLevel).toBe('ultra')
  })

  it('round-trips the profile composer example and omits it when absent', () => {
    const agentProfile = {
      id: 'default',
      name: 'Default',
      composerPlaceholder: 'Example: Explain this project.',
    }
    const metadata = metadataFor(conversation({ agentProfile }))
    expect(metadata.agent_profile).toEqual({
      id: 'default',
      name: 'Default',
      composer_placeholder: 'Example: Explain this project.',
    })
    const restored = mergeConversationMeta(
      undefined,
      sessionMeta({ metadata, message_count: 0 }),
    )
    expect(restored.agentProfile).toEqual(agentProfile)

    // Sessions written before the field existed restore without it.
    const legacy = metadataFor(
      conversation({ agentProfile: { id: 'default', name: 'Default' } }),
    )
    expect(legacy.agent_profile).toEqual({ id: 'default', name: 'Default' })
  })

  it('preserves harness linkage and appearance across whole-object writes', () => {
    const next = metadataFor(
      conversation({
        model: 'provider::current-model',
        workingDir: null,
        sessionMetadata: {
          surface: 'harness',
          parent_session_id: 'console-parent',
          parent_turn_id: 'turn-parent',
          function_call_id: 'call-spawn-1',
          depth: 1,
          spawned_by: 'agent',
          skills: ['stale'],
          fs_scope: { root: '/stale' },
          thinking_level: 'low',
          subagent_display: {
            name: 'Frontend',
            icon: 'code',
            color: 'blue',
          },
        },
      }),
    )

    expect(next).toEqual({
      surface: 'console',
      model: 'provider::current-model',
      parent_session_id: 'console-parent',
      parent_turn_id: 'turn-parent',
      function_call_id: 'call-spawn-1',
      depth: 1,
      spawned_by: 'agent',
      subagent_display: {
        name: 'Frontend',
        icon: 'code',
        color: 'blue',
      },
    })
  })

  it('persists a non-default thinking level and clears a stale one at default', () => {
    expect(
      metadataFor(conversation({ thinkingLevel: 'high' })).thinking_level,
    ).toBe('high')
    expect(
      metadataFor(
        conversation({
          thinkingLevel: 'default',
          sessionMetadata: { thinking_level: 'low' },
        }),
      ),
    ).not.toHaveProperty('thinking_level')
  })
})

describe('mergeSessionListSnapshot', () => {
  it('preserves a session created while the initial list request was in flight', () => {
    const draft = conversation({ id: 'draft', draft: true })
    const concurrent = conversation({
      id: 'created-live',
      title: 'created live',
    })
    const listed = sessionMeta({ session_id: 'listed' })

    const next = mergeSessionListSnapshot([draft, concurrent], [listed])

    expect(next.map((item) => item.id)).toEqual([
      'draft',
      'created-live',
      'listed',
    ])
  })
})

describe('markBackgroundedStale', () => {
  // Regression: transcript events subscribe for the ACTIVE session only, so
  // a session backgrounded mid-turn misses entry updates (a function call
  // freezes as `ƒ …` with empty request/response). Staling it on switch
  // makes re-activation re-hydrate from durable truth.
  it('marks hydrated backgrounded sessions stale, leaves the active one', () => {
    const sessions = [
      conversation({ id: 'active', hydrated: true }),
      conversation({ id: 'backgrounded', hydrated: true }),
      conversation({ id: 'draft', draft: true, hydrated: true }),
      conversation({ id: 'never-opened', hydrated: false }),
    ]

    const next = markBackgroundedStale(sessions, 'active')

    expect(next.find((c) => c.id === 'active')?.hydrated).toBe(true)
    expect(next.find((c) => c.id === 'backgrounded')?.hydrated).toBe(false)
    // Drafts are local-only (no server transcript to refetch).
    expect(next.find((c) => c.id === 'draft')?.hydrated).toBe(true)
    expect(next.find((c) => c.id === 'never-opened')?.hydrated).toBe(false)
  })

  it('returns the same array when nothing needs staling', () => {
    const sessions = [
      conversation({ id: 'active', hydrated: true }),
      conversation({ id: 'never-opened', hydrated: false }),
    ]
    expect(markBackgroundedStale(sessions, 'active')).toBe(sessions)
  })
})

describe('markUnwatchedStale', () => {
  it('keeps every watched panel live while staling only hidden sessions', () => {
    const sessions = [
      conversation({ id: 'left-panel', hydrated: true }),
      conversation({ id: 'right-panel', hydrated: true }),
      conversation({ id: 'hidden', hydrated: true }),
      conversation({ id: 'draft', draft: true, hydrated: true }),
    ]

    const next = markUnwatchedStale(
      sessions,
      new Set(['left-panel', 'right-panel']),
    )

    expect(next.find((c) => c.id === 'left-panel')?.hydrated).toBe(true)
    expect(next.find((c) => c.id === 'right-panel')?.hydrated).toBe(true)
    expect(next.find((c) => c.id === 'hidden')?.hydrated).toBe(false)
    expect(next.find((c) => c.id === 'draft')?.hydrated).toBe(true)
  })

  it('preserves identity when all hydrated server sessions are watched', () => {
    const sessions = [
      conversation({ id: 'left-panel', hydrated: true }),
      conversation({ id: 'right-panel', hydrated: true }),
    ]

    expect(
      markUnwatchedStale(sessions, new Set(['left-panel', 'right-panel'])),
    ).toBe(sessions)
  })
})

describe('mergeHydratedTranscript', () => {
  const opts = { sessionId: 'console-1', working: false }

  function assistantItem(entryId: string, text: string): TranscriptItem {
    return {
      entry_id: entryId,
      message: {
        role: 'assistant',
        content: [{ type: 'text', text }],
        stop_reason: 'end',
        model: 'm',
        provider: 'p',
        timestamp: 2,
      },
    }
  }
  const toMessages = (items: TranscriptItem[]) =>
    transcriptToMessages(items, 'console-1', { working: false })

  // Regression: an update landing while the hydration fetch was in flight is
  // newer than the snapshot; without the replay the older read wins and
  // `hydrated: true` pins the stale text until the next session switch.
  it('replays a mid-fetch upsert over the older fetched snapshot', () => {
    const merged = mergeHydratedTranscript(
      toMessages([assistantItem('e1', 'old partial')]),
      [],
      [{ item: assistantItem('e1', 'final text'), updated: true }],
      opts,
    )
    expect(merged).toHaveLength(1)
    expect(merged[0]).toMatchObject({ id: 'e1:0', content: 'final text' })
  })

  it('replays entries the read lacks in chain order, not arrival order', () => {
    const merged = mergeHydratedTranscript(
      toMessages([assistantItem('e1', 'a')]),
      [],
      [
        {
          item: { ...assistantItem('e3', 'c'), parent_id: 'e2' },
          updated: false,
        },
        {
          item: { ...assistantItem('e2', 'b'), parent_id: 'e1' },
          updated: false,
        },
      ],
      opts,
    )
    expect(merged.map((m) => m.id)).toEqual(['e1:0', 'e2:0', 'e3:0'])
  })

  describe('a page with the brief of a result', () => {
    const call: TranscriptItem = {
      entry_id: 'e1',
      message: {
        role: 'assistant',
        content: [
          {
            type: 'function_call',
            id: 'fc_1',
            function_id: 'coder::read-file',
            arguments: { path: 'a.ts' },
          },
        ],
        stop_reason: 'function_call',
        model: 'm',
        provider: 'p',
        timestamp: 2,
      },
    }
    const result = (lines: number, revision = 0): TranscriptItem => ({
      entry_id: 'e2',
      revision,
      message: {
        role: 'function_result',
        function_call_id: 'fc_1',
        function_id: 'coder::read-file',
        content: [{ type: 'text', text: 'a line\n'.repeat(lines) }],
        details: null,
        is_error: false,
        timestamp: 3,
      },
    })
    const inBrief = (lines: number, revision: number): TranscriptItem => {
      const { message } = result(lines)
      if (message?.role !== 'function_result') throw new Error('no result')
      return {
        entry_id: 'e2',
        message: { ...message, content: [], details: null },
        elided: true,
        brief: briefOf(message) ?? undefined,
        revision,
      }
    }
    const merge = (revision: number, id?: string) =>
      mergeHydratedTranscript(
        toMessages([call, inBrief(900, revision)]),
        toMessages([call, result(900)]).map((m) => (id ? { ...m, id } : m)),
        [],
        opts,
      )

    it('keeps the output of a row that was opened', () => {
      expect(merge(0)).toEqual([
        expect.objectContaining({
          unloaded: false,
          brief: undefined,
          output: {
            content: [{ type: 'text', text: 'a line\n'.repeat(900) }],
            details: null,
          },
        }),
      ])
    })

    it('keeps the output, or drops it, also inside a longer run', () => {
      const elided = (revision: number): TranscriptItem[] => {
        const { message } = result(1)
        if (message?.role !== 'function_result') throw new Error('no result')
        return [
          { ...call, elided: true },
          {
            entry_id: 'e2',
            message: { ...message, content: [], details: null },
            elided: true,
            revision,
          },
        ]
      }
      const [same, changed] = [0, 1].map((revision) =>
        mergeHydratedTranscript(
          toMessages(elided(revision)),
          toMessages([call, result(900)]),
          [],
          opts,
        ),
      )
      expect(same).toEqual([
        expect.objectContaining({ unloaded: false, resultRevision: 0 }),
      ])
      expect(changed).toEqual([
        expect.objectContaining({
          input: { path: 'a.ts' },
          unloaded: true,
          output: undefined,
          resultRevision: 1,
        }),
      ])
    })

    it('keeps a brief separate from a waiting call in another session', () => {
      const waiting: Message = {
        id: 'local',
        role: 'function-call',
        functionCallId: 'fc_1',
        functionId: 'shell::exec',
        sessionId: 'child',
        input: { command: 'make' },
        pendingApproval: true,
        createdAt: 4,
      }
      const rows = mergeHydratedTranscript(
        toMessages([call, inBrief(900, 0)]),
        [waiting],
        [],
        opts,
      )
      expect(rows).toHaveLength(2)
      expect(rows).toContainEqual(waiting)
      expect(rows.find((row) => row.id === 'e1:0')).toMatchObject({
        pendingApproval: false,
        unloaded: true,
        brief: { details: null },
      })
    })

    it('takes over the row an approval made, with its output', () => {
      expect(merge(0, 'local')).toEqual([
        expect.objectContaining({ id: 'e1:0', unloaded: false }),
      ])
    })

    it('drops it when the result has changed since', () => {
      for (const rows of [merge(1), merge(1, 'local')]) {
        expect(rows).toEqual([expect.objectContaining({ unloaded: true })])
        expect(rows[0]).not.toHaveProperty('output')
      }
    })
  })

  // Regression: the row an approval made and the row of the page are the same
  // call. Both stood in the chat, the one with the buttons without its words.
  describe('a call that waits for approval before its entry is here', () => {
    const held: Message = {
      id: 'local',
      role: 'function-call',
      functionId: 'shell::exec',
      input: { command: 'date' },
      running: false,
      pendingApproval: true,
      functionCallId: 'fc_1',
      sessionId: 'console-1',
      namespace: 'default',
      createdAt: 1,
    }
    const call = (elided: boolean): TranscriptItem => ({
      entry_id: 'e1',
      ...(elided ? { elided: true } : {}),
      message: {
        role: 'assistant',
        content: [
          {
            type: 'function_call',
            id: 'fc_1',
            function_id: 'agent_call',
            arguments: {
              function: 'shell::exec',
              description: 'Look at the clock',
              ...(elided ? {} : { payload: { command: 'date' } }),
            },
          },
        ],
        stop_reason: 'function_call',
        model: 'm',
        provider: 'p',
        timestamp: 2,
      },
    })
    const result = (elided: boolean): TranscriptItem => ({
      entry_id: 'e2',
      ...(elided ? { elided: true } : {}),
      message: {
        role: 'function_result',
        function_call_id: 'fc_1',
        function_id: 'shell::exec',
        content: elided ? [] : [{ type: 'text', text: 'noon' }],
        details: null,
        is_error: false,
        timestamp: 3,
      },
    })
    const working = { sessionId: 'console-1', working: true }
    const page = (items: TranscriptItem[]) =>
      transcriptToMessages(items, 'console-1', { working: true })

    it.each([false, true])(
      'is one row, with both halves (elided: %s)',
      (elided) => {
        const merged = mergeHydratedTranscript(
          page([call(elided)]),
          [held],
          [],
          working,
        )
        expect(merged).toHaveLength(1)
        expect(merged[0]).toMatchObject({
          id: 'e1:0',
          description: 'Look at the clock',
          input: { command: 'date' },
          pendingApproval: true,
          running: false,
          namespace: 'default',
        })
        // The next read changes nothing: the request is still open.
        expect(
          mergeHydratedTranscript(page([call(elided)]), merged, [], working),
        ).toEqual(merged)
      },
    )

    it.each([false, true])(
      'does not wait any more once the page has its result (elided: %s)',
      (elided) => {
        const items = [call(elided), result(elided)]
        const merged = mergeHydratedTranscript(page(items), [held], [], working)
        expect(merged).toEqual(page(items))
      },
    )

    it('stays open when its entry came in before the read, and again with it', () => {
      const live = applyEntryUpsert([held], call(false), working)
      const again = [{ item: call(false), updated: false }]
      for (const upserts of [[], again]) {
        const merged = mergeHydratedTranscript(
          page([call(false)]),
          live,
          upserts,
          working,
        )
        expect(merged).toHaveLength(1)
        expect(merged[0]).toMatchObject({
          pendingApproval: true,
          running: false,
        })
      }
    })

    it('stays a call of another machine when its entry comes', () => {
      const away: Message = { ...held, calledNamespace: 'laptop' }
      const live = applyEntryUpsert([away], call(false), working)
      for (const window of [[away], live]) {
        const merged = mergeHydratedTranscript(
          page([call(false)]),
          window,
          [],
          working,
        )
        expect(merged).toHaveLength(1)
        expect(merged[0]).toMatchObject({ calledNamespace: 'laptop' })
        // Also once it is over.
        const over = mergeHydratedTranscript(
          page([call(false), result(false)]),
          window,
          [],
          working,
        )
        expect(over).toHaveLength(1)
        expect(over[0]).toMatchObject({ calledNamespace: 'laptop' })
        expect(over[0]).not.toMatchObject({ pendingApproval: true })
      }
    })

    it('leaves an older call alone that had the same id', () => {
      const older = page([call(false), result(false)])
      const newer = page([{ ...call(false), entry_id: 'e9' }]).map((m) => ({
        ...m,
        output: 'midnight',
      })) as Message[]
      const merged = mergeHydratedTranscript(older, newer, [], working)
      expect(merged.find((m) => m.id === 'e1:0')).toEqual(older[0])
    })

    it('gives a call that was cut off no result of a later one with its id', () => {
      const later = [
        { ...call(true), entry_id: 'e9' },
        { ...result(true), entry_id: 'r9' },
      ]
      const merged = mergeHydratedTranscript(
        page([call(true), ...later]),
        page([call(false)]),
        [],
        working,
      )
      const row = (id: string) =>
        merged.find((m) => m.id === id) as FunctionCallMessage
      expect(row('e1:0').resultEntryId).toBeUndefined()
      expect(row('e1:0').unloaded).toBeFalsy()
      expect(row('e9:0').resultEntryId).toBe('r9')
    })

    it('keeps a result that only this window has', () => {
      const own: Message = { ...held, pendingApproval: false, output: 'noon' }
      const merged = mergeHydratedTranscript(
        page([call(false)]),
        [own],
        [],
        working,
      )
      expect(merged).toHaveLength(1)
      expect(merged[0]).toMatchObject({
        id: 'e1:0',
        output: 'noon',
        running: false,
      })
    })
  })

  it('keeps live-only messages the read did not return', () => {
    const merged = mergeHydratedTranscript(
      toMessages([assistantItem('e1', 'a')]),
      toMessages([assistantItem('local-1', 'pending')]),
      [],
      opts,
    )
    expect(merged.map((m) => m.id)).toEqual(['e1:0', 'local-1:0'])
  })

  // Regression: rows the page lacks (a provisional failure card whose durable
  // record never landed, a local `/compact` row) were appended on every
  // re-hydration, so they jumped below all newer messages again and again.
  it('keeps live-only rows at their window position, not at the end', () => {
    const live = toMessages([
      assistantItem('e1', 'a'),
      assistantItem('e_t_x_error', 'failed'),
      assistantItem('local-compact', '/compact'),
      assistantItem('e2', 'b'),
    ])
    const merged = mergeHydratedTranscript(
      toMessages([
        assistantItem('e1', 'a'),
        assistantItem('e2', 'b'),
        assistantItem('e3', 'c'),
      ]),
      live,
      [],
      opts,
    )
    expect(merged.map((m) => m.id)).toEqual([
      'e1:0',
      'e_t_x_error:0',
      'local-compact:0',
      'e2:0',
      'e3:0',
    ])
  })

  it('places a live-only row before its successor when no earlier row is on the page', () => {
    const merged = mergeHydratedTranscript(
      toMessages([assistantItem('e2', 'b'), assistantItem('e3', 'c')]),
      toMessages([assistantItem('local-1', 'note'), assistantItem('e2', 'b')]),
      [],
      opts,
    )
    expect(merged.map((m) => m.id)).toEqual(['local-1:0', 'e2:0', 'e3:0'])
  })

  // Regression: a tail page elides the inside of a run and drops thinking
  // blocks, so a call the window holds as `e_a:2` comes back as the
  // placeholder `e_a:1`. Matching by segment id re-appended the live card
  // after the final answer (and left the placeholder in place).
  it('replaces an elided page entry with the whole live rows in place', () => {
    const callItem = (elided: boolean, text = 'phase 1'): TranscriptItem => ({
      entry_id: 'e_a',
      ...(elided ? { elided: true } : {}),
      message: {
        role: 'assistant',
        content: [
          ...(elided ? [] : [{ type: 'thinking' as const, text: 'hmm' }]),
          { type: 'text', text },
          {
            type: 'function_call',
            id: 'c1',
            function_id: 'shell::run',
            arguments: elided ? {} : { cmd: 'ls' },
          },
        ],
        stop_reason: 'function_call',
        model: 'm',
        provider: 'p',
        timestamp: 2,
      },
    })
    const resultItem = (elided: boolean): TranscriptItem => ({
      entry_id: 'e_r1',
      ...(elided ? { elided: true } : {}),
      message: {
        role: 'function_result',
        function_call_id: 'c1',
        function_id: 'shell::run',
        content: elided ? [] : [{ type: 'text', text: 'out' }],
        details: null,
        is_error: false,
        timestamp: 3,
      },
    })
    const final = assistantItem('e_b', 'final answer')
    const live = toMessages([callItem(false), resultItem(false), final])
    const fetched = toMessages([callItem(true), resultItem(true), final])

    const merged = mergeHydratedTranscript(fetched, live, [], opts)
    expect(merged.map((m) => `${m.id}:${m.role}`)).toEqual([
      'e_a:0:thought',
      'e_a:1:assistant',
      'e_a:2:function-call',
      'e_b:0:assistant',
    ])
    const call = merged[2]
    expect(call.role === 'function-call' && call.output).toBeTruthy()
    expect(merged.some((m) => m.role === 'function-call' && m.unloaded)).toBe(
      false,
    )

    // The same when an update brought the call whole during the read: its text
    // is the newer one, and the result is still this window's.
    const updated = mergeHydratedTranscript(
      fetched,
      live,
      [{ item: callItem(false, 'phase 1, corrected'), updated: true }],
      opts,
    )
    expect(updated.map((m) => m.id)).toEqual(merged.map((m) => m.id))
    expect(updated[1]).toMatchObject({ content: 'phase 1, corrected' })
    expect(updated[2]).toMatchObject({
      input: { cmd: 'ls' },
      output: call.role === 'function-call' ? call.output : null,
      running: false,
      unloaded: false,
    })

    // The call ended while nobody looked: the page knows, the window does not.
    const running = toMessages([callItem(false)]).map((m) =>
      m.role === 'function-call' ? { ...m, running: true } : m,
    )
    const ended = mergeHydratedTranscript(fetched, running, [], opts)
    expect(ended[2]).toMatchObject({
      input: { cmd: 'ls' },
      running: false,
      unloaded: true,
      resultEntryId: 'e_r1',
    })
    // The next reconnect keeps the reply whole: its thought and that input.
    expect(mergeHydratedTranscript(fetched, ended, [], opts)).toEqual(ended)
  })

  it('lets the page stand for an entry it holds whole', () => {
    const merged = mergeHydratedTranscript(
      toMessages([assistantItem('e1', 'page copy')]),
      toMessages([assistantItem('e1', 'live copy')]),
      [],
      opts,
    )
    expect(merged.map((m) => m.id)).toEqual(['e1:0'])
    expect(merged[0]).toMatchObject({ content: 'page copy' })
  })

  it('keeps a legacy migration unmodified when hidden durable hydration proves the session started', () => {
    const hidden: TranscriptItem = {
      entry_id: 'e_t1_transient_resume_1',
      message: {
        role: 'user',
        content: [{ type: 'text', text: 'resume internally' }],
        timestamp: 2,
      },
    }
    const candidate = mergeConversationMeta(
      undefined,
      sessionMeta({
        metadata: {
          system_prompt: {
            choice: 'default',
            strategy: 'enrich',
            addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
          },
        },
      }),
    )

    const fetched = mergeHydratedConversation(candidate, [hidden], [])
    const buffered = mergeHydratedConversation(
      candidate,
      [],
      [{ item: hidden, updated: false }],
    )

    for (const hydrated of [fetched, buffered]) {
      expect(hydrated).toMatchObject({
        started: true,
        hydrated: true,
        messages: [],
      })
      expect(hydrated.skills).toBeUndefined()
      expect(hydrated.systemPrompt?.addons).toEqual([
        { kind: 'skill', name: 'review', body: 'legacy body' },
      ])
      expect(preSendMetaUpdate(hydrated)).toBeNull()
    }
  })
})

/* Paged hydration: the read is the newest page, not the whole path. A
   re-read (reconnect) must keep the pages the reader already scrolled into
   when the new page joins onto them, and start over when it does not. */
describe('rehydrateTranscript', () => {
  const opts = { sessionId: 'console-1', working: false }

  function userItem(entryId: string, text: string): TranscriptItem {
    return {
      entry_id: entryId,
      message: {
        role: 'user',
        content: [{ type: 'text', text }],
        timestamp: 1,
      },
    }
  }
  const toMessages = (items: TranscriptItem[]) =>
    transcriptToMessages(items, 'console-1', { working: false })

  it('keeps older loaded pages when the page joins onto the window', () => {
    const window = toMessages([
      userItem('e_1', 'one'),
      userItem('e_2', 'two'),
      userItem('e_3', 'three'),
      userItem('e_4', 'four'),
    ])
    const current = conversation({
      messages: window,
      history: { hasMore: true, oldestEntryId: 'e_1' },
    })
    const { messages, history } = rehydrateTranscript(
      current,
      toMessages([userItem('e_3', 'three'), userItem('e_4', 'four (edited)')]),
      { hasMore: true, oldestEntryId: 'e_3' },
      [],
      opts,
    )
    expect(messages.map((m) => m.id)).toEqual(['e_1', 'e_2', 'e_3', 'e_4'])
    expect(messages[3]).toMatchObject({ content: 'four (edited)' })
    // The window still reaches back to where the reader had scrolled.
    expect(history).toEqual({ hasMore: true, oldestEntryId: 'e_1' })
  })

  it('keeps live-only rows that sit inside the replaced range', () => {
    const current = conversation({
      messages: [
        ...toMessages([userItem('e_1', 'one'), userItem('e_2', 'two')]),
        {
          id: 'notice-local',
          role: 'system',
          kind: 'notice',
          content: 'working dir changed',
          createdAt: 5,
        },
      ],
      history: { hasMore: false },
    })
    const { messages } = rehydrateTranscript(
      current,
      toMessages([userItem('e_1', 'one'), userItem('e_2', 'two')]),
      { hasMore: false, oldestEntryId: 'e_1' },
      [],
      opts,
    )
    expect(messages.map((m) => m.id)).toEqual(['e_1', 'e_2', 'notice-local'])
  })

  it('resets when the page does not overlap the window', () => {
    const current = conversation({
      messages: [
        ...toMessages([userItem('e_1', 'one'), userItem('e_2', 'two')]),
        {
          id: 'notice-local',
          role: 'system',
          kind: 'notice',
          content: 'kept: not a durable entry',
          createdAt: 5,
        },
      ],
      history: { hasMore: false, oldestEntryId: 'e_1' },
    })
    const { messages, history } = rehydrateTranscript(
      current,
      toMessages([userItem('e_40', 'forty'), userItem('e_41', 'forty-one')]),
      { hasMore: true, oldestEntryId: 'e_40' },
      [],
      opts,
    )
    // Durable rows above the page are gone (scrolling up reloads them); the
    // local notice survives the replay as it always has.
    expect(messages.map((m) => m.id)).toEqual(['e_40', 'e_41', 'notice-local'])
    expect(history).toEqual({ hasMore: true, oldestEntryId: 'e_40' })
  })

  /* A brand-new session's first read can answer before the harness wrote
     anything; the optimistic user row must survive as it did before paging. */
  it('keeps everything when the page is empty', () => {
    const current = conversation({
      messages: toMessages([userItem('e_idem_1', 'first prompt')]),
    })
    const { messages, history } = rehydrateTranscript(
      current,
      [],
      { hasMore: false },
      [],
      opts,
    )
    expect(messages.map((m) => m.id)).toEqual(['e_idem_1'])
    expect(history).toEqual({ hasMore: false })
  })

  it('stores the page edge on the conversation through mergeHydratedConversation', () => {
    const hydrated = mergeHydratedConversation(
      conversation({}),
      [userItem('e_7', 'seven')],
      [],
      { hasMore: true, oldestEntryId: 'e_7' },
    )
    expect(hydrated.history).toEqual({ hasMore: true, oldestEntryId: 'e_7' })
    expect(hydrated.hydrated).toBe(true)
    // The full-read fallback (no page) has nothing above it.
    expect(
      mergeHydratedConversation(
        conversation({}),
        [userItem('e_7', 'seven')],
        [],
      ).history,
    ).toEqual({ hasMore: false })
  })
})

describe('completeFailedHydration', () => {
  it('reaches a terminal state without replacing live or optimistic messages', () => {
    const messages: Conversation['messages'] = [
      {
        id: 'live-1',
        role: 'assistant',
        content: 'partial live response',
        createdAt: 2_100,
      },
      {
        id: 'optimistic-1',
        role: 'user',
        content: 'pending prompt',
        createdAt: 2_200,
      },
    ]
    const current = conversation({ messages, hydrated: false })

    const next = completeFailedHydration(current)

    expect(next.hydrated).toBe(true)
    expect(next.messages).toBe(messages)
    expect(next.status).toBe(current.status)
    expect(next.updatedAt).toBe(current.updatedAt)
  })

  it('is idempotent after hydration has already completed', () => {
    const current = conversation({ hydrated: true })

    expect(completeFailedHydration(current)).toBe(current)
  })
})

describe('withoutUnsentMessage', () => {
  const ask = (id: string) => ({
    id,
    role: 'user' as const,
    content: id,
    createdAt: 1,
  })
  const idle = {
    id: 's-1',
    title: 'Chat',
    model: null,
    messages: [],
    status: 'idle',
    createdAt: 1,
    updatedAt: 1,
  } as Conversation
  const drop = { keepRow: false }

  it('takes the row out and stops waiting for its turn', () => {
    const next = withoutUnsentMessage(
      appendMessageToConversation(idle, ask('a')),
      'a',
      drop,
    )
    expect(next.messages).toEqual([])
    expect(next.status).toBe('idle')
  })

  it('gives back what the chat said before, with its reason', () => {
    const asking = {
      ...idle,
      status: 'done',
      statusReason: 'waiting for your answer',
    } as Conversation
    const next = withoutUnsentMessage(
      appendMessageToConversation(asking, ask('a')),
      'a',
      drop,
    )
    expect(next).toMatchObject({
      status: 'done',
      statusReason: 'waiting for your answer',
    })
  })

  it('gives back a used-up limit, which is no other failure', () => {
    const limited = {
      ...idle,
      status: 'error',
      statusFailure: { code: 'llm.usage_limit', resetsAtMs: 9 },
    } as Conversation
    const sent = appendMessageToConversation(limited, ask('a'))
    expect(sent.statusFailure).toBeUndefined()
    expect(withoutUnsentMessage(sent, 'a', drop)).toMatchObject({
      status: 'error',
      statusFailure: { code: 'llm.usage_limit', resetsAtMs: 9 },
    })
  })

  it('keeps a row that may have arrived, and stops waiting all the same', () => {
    const next = withoutUnsentMessage(
      appendMessageToConversation(idle, ask('a')),
      'a',
      { keepRow: true },
    )
    expect(next.messages.map((m) => m.id)).toEqual(['a'])
    expect(next.status).toBe('idle')
  })

  it('leaves a turn the server has reported since', () => {
    const working = applyConversationStatusEvent(
      appendMessageToConversation(idle, ask('a')),
      {
        session_id: 's-1',
        status: 'working',
        previous_status: 'idle',
        timestamp: 5,
      } as Parameters<typeof applyConversationStatusEvent>[1],
    )
    expect(withoutUnsentMessage(working, 'a', drop).status).toBe('working')
  })

  it('leaves the turn a later message waits for', () => {
    const both = appendMessageToConversation(
      appendMessageToConversation(idle, ask('a')),
      ask('b'),
    )
    const next = withoutUnsentMessage(both, 'a', drop)
    expect(next.status).toBe('working')
    expect(withoutUnsentMessage(next, 'b', drop).status).toBe('idle')
  })
})

describe('appendMessageToConversation', () => {
  // Regression: the view asks for a row from what it last drew. The call's
  // entry had come in since, and the call stood there twice.
  it('puts a request for approval on the row the call has by now', () => {
    const row: Message = {
      id: 'e1:0',
      role: 'function-call',
      functionId: 'shell::exec',
      description: 'Look at the clock',
      input: { command: 'date' },
      running: true,
      functionCallId: 'fc_1',
      createdAt: 1,
    }
    const request: Message = {
      id: 'local',
      role: 'function-call',
      functionId: 'shell::exec',
      input: { command: 'date' },
      running: false,
      pendingApproval: true,
      functionCallId: 'fc_1',
      sessionId: 'console-1',
      namespace: 'default',
      createdAt: 2,
    }
    const chat = (messages: Message[]) =>
      conversation({ id: 'console-1', messages })
    expect(appendMessageToConversation(chat([row]), request).messages).toEqual([
      {
        ...row,
        running: false,
        pendingApproval: true,
        unresolvedTarget: false,
        sessionId: 'console-1',
        namespace: 'default',
      },
    ])
    // One that is over doesn't wait again, and another call gets its own row.
    const over: Message = { ...row, running: false, output: 'noon' }
    expect(appendMessageToConversation(chat([over]), request).messages).toEqual(
      [over],
    )
    expect(
      appendMessageToConversation(chat([row]), {
        ...request,
        functionCallId: 'fc_2',
      }).messages,
    ).toHaveLength(2)
  })

  it('marks a session working as soon as the user send is appended', () => {
    const next = appendMessageToConversation(
      conversation({ status: 'idle', messages: [] }),
      {
        id: 'm1',
        role: 'user',
        content: 'start',
        createdAt: 3_000,
      },
      3_500,
    )

    expect(next.status).toBe('working')
    expect(next.statusReason).toBeUndefined()
    expect(next.updatedAt).toBe(3_500)
  })

  it('a client-handled command row never marks the session working', () => {
    // `/compact` is answered by the console, not the harness: no turn follows,
    // so no `session::on-status-changed` would ever clear a `working` flip.
    const next = appendMessageToConversation(
      conversation({ status: 'idle', messages: [] }),
      {
        id: 'm1',
        role: 'user',
        content: '/compact keep the plan',
        command: true,
        createdAt: 3_000,
      },
      3_500,
    )

    expect(next.status).toBe('idle')
    expect(next.messages).toHaveLength(1)
    expect(next.updatedAt).toBe(3_500)
    // Nor does it seed the title the way a first real prompt does.
    expect(next.title).toBe(
      conversation({ status: 'idle', messages: [] }).title,
    )
  })

  it('the first ask after a command row still names the chat', () => {
    // `/compact` first, then a real question: the question is the first
    // ask, so it seeds the title (and the heading request keyed on it).
    const afterCommand = appendMessageToConversation(
      conversation({ status: 'idle', messages: [] }),
      {
        id: 'm1',
        role: 'user',
        content: '/compact',
        command: true,
        createdAt: 3_000,
      },
      3_500,
    )
    const next = appendMessageToConversation(
      afterCommand,
      {
        id: 'm2',
        role: 'user',
        content: 'Fix the login redirect loop',
        createdAt: 4_000,
      },
      4_500,
    )
    expect(next.title).toBe('Fix the login redirect loop')
  })

  it('upserts a durable lifecycle notice over its live fallback', () => {
    const next = appendMessageToConversation(
      conversation({
        messages: [
          {
            id: 'e_t-1_error',
            role: 'system',
            kind: 'notice',
            tone: 'error',
            content: 'response failed',
            provisional: true,
            createdAt: 3_000,
          },
        ],
      }),
      {
        id: 'e_t-1_error',
        role: 'system',
        kind: 'notice',
        tone: 'error',
        content: 'turn failed [llm.transient] — exact reason',
        createdAt: 3_100,
      },
    )

    expect(next.messages).toHaveLength(1)
    expect(next.messages[0]).toMatchObject({
      id: 'e_t-1_error',
      content: 'turn failed [llm.transient] — exact reason',
    })
    expect(next.messages[0]).not.toHaveProperty('provisional')
  })

  it('does not overwrite a durable lifecycle notice with a late live fallback', () => {
    const next = appendMessageToConversation(
      conversation({
        messages: [
          {
            id: 'e_t-1_error',
            role: 'system',
            kind: 'notice',
            tone: 'error',
            content: 'turn failed [llm.permanent] — exact reason',
            createdAt: 3_000,
          },
        ],
      }),
      {
        id: 'e_t-1_error',
        role: 'system',
        kind: 'notice',
        tone: 'error',
        content: 'response failed: fallback reason',
        provisional: true,
        createdAt: 3_100,
      },
    )

    expect(next.messages).toHaveLength(1)
    expect(next.messages[0]).toMatchObject({
      id: 'e_t-1_error',
      content: 'turn failed [llm.permanent] — exact reason',
    })
    expect(next.messages[0]).not.toHaveProperty('provisional')
  })
})

describe('mergeConversationMeta / system_prompt', () => {
  it('defaults when the key is absent', () => {
    const next = mergeConversationMeta(undefined, sessionMeta({}))
    expect(next.systemPrompt).toEqual(DEFAULT_SYSTEM_PROMPT_STATE)
  })

  it('restores a named choice with its strategy and resolved body', () => {
    const next = mergeConversationMeta(
      undefined,
      sessionMeta({
        metadata: {
          system_prompt: {
            choice: { named: 'pirate' },
            strategy: 'override',
            named_body: 'Arr.',
          },
        },
      }),
    )
    expect(next.systemPrompt).toEqual({
      choice: { named: 'pirate' },
      strategy: 'override',
      namedBody: 'Arr.',
      customText: '',
      addons: [],
    })
  })

  it('degrades malformed persisted values to the default without throwing', () => {
    // Untrusted wire JSON: a string, a bare `custom`, and a missing name all
    // have to fall back rather than produce a half-built choice.
    for (const system_prompt of [
      'pirate',
      42,
      null,
      { strategy: 'override' },
      { choice: 'custom' },
      { choice: { named: 7 } },
    ]) {
      const next = mergeConversationMeta(
        undefined,
        sessionMeta({ metadata: { system_prompt } }),
      )
      expect(next.systemPrompt).toEqual(DEFAULT_SYSTEM_PROMPT_STATE)
    }
  })

  it('unknown strategies fall back to enrich, never to an invalid value', () => {
    const next = mergeConversationMeta(
      undefined,
      sessionMeta({
        metadata: {
          system_prompt: { choice: { named: 'p' }, strategy: 'sideways' },
        },
      }),
    )
    expect(next.systemPrompt?.strategy).toBe('enrich')
  })

  it('restores an ID-only skill subset from session metadata', () => {
    const next = mergeConversationMeta(
      undefined,
      sessionMeta({ metadata: { skills: ['review', 'release'] } }),
    )

    expect(next.skills).toEqual(['review', 'release'])
    expect(next.systemPrompt).toEqual(DEFAULT_SYSTEM_PROMPT_STATE)
  })

  it('ignores legacy prompt add-ons', () => {
    const next = mergeConversationMeta(
      undefined,
      sessionMeta({
        metadata: {
          system_prompt: {
            choice: 'default',
            strategy: 'enrich',
            addons: [{ kind: 'prompt', name: 'tone', body: 'Be concise.' }],
          },
        },
      }),
    )

    expect(next.systemPrompt).toEqual(DEFAULT_SYSTEM_PROMPT_STATE)
    expect(
      toSelection(next.systemPrompt ?? DEFAULT_SYSTEM_PROMPT_STATE),
    ).toBeNull()
  })

  it('keeps a zero-count legacy selection intact until hydration proves it empty', () => {
    const next = mergeConversationMeta(
      undefined,
      sessionMeta({
        message_count: 0,
        metadata: {
          system_prompt: {
            choice: 'default',
            strategy: 'enrich',
            addons: [
              { kind: 'skill', name: 'review', body: 'legacy body' },
              { kind: 'prompt', name: 'tone', body: 'Be concise.' },
            ],
          },
        },
      }),
    )

    expect(next.skills).toBeUndefined()
    expect(next.started).toBe(false)
    expect(next.systemPrompt?.addons).toEqual([
      { kind: 'skill', name: 'review', body: 'legacy body' },
    ])
    expect(preSendMetaUpdate(next)).toBeNull()
  })

  it('does not write metadata for an ordinary materialized zero-message session', () => {
    const next = mergeConversationMeta(
      undefined,
      sessionMeta({ metadata: { model: 'provider::model', mode: 'agent' } }),
    )

    expect(preSendMetaUpdate(next)).toBeNull()
  })

  it('leaves established legacy skill bodies alone', () => {
    const next = mergeConversationMeta(
      undefined,
      sessionMeta({
        message_count: 2,
        metadata: {
          system_prompt: {
            choice: 'default',
            strategy: 'enrich',
            addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
          },
        },
      }),
    )

    expect(next.skills).toBeUndefined()
    expect(next.started).toBe(true)
    expect(next.systemPrompt?.addons).toEqual([
      { kind: 'skill', name: 'review', body: 'legacy body' },
    ])
  })

  it('persists only selected IDs for new sessions', () => {
    const metadata = metadataFor(
      conversation({
        model: 'provider::model',
        skills: ['review', 'release'],
        systemPrompt: DEFAULT_SYSTEM_PROMPT_STATE,
      }),
    )

    expect(metadata).toEqual({
      surface: 'console',
      model: 'provider::model',
      skills: ['review', 'release'],
    })
    expect(JSON.stringify(metadata)).not.toContain('body')
  })

  it('migrates only after empty hydration and preserves the complete metadata object', () => {
    const candidate = mergeConversationMeta(
      undefined,
      sessionMeta({
        metadata: {
          surface: 'console',
          model: 'provider::model',
          parent_session_id: 'console-parent',
          function_call_id: 'call-1',
          depth: 2,
          spawned_by: 'agent',
          foreign: { keep: true },
          system_prompt: {
            choice: 'default',
            strategy: 'enrich',
            addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
          },
        },
      }),
    )
    expect(preSendMetaUpdate(candidate)).toBeNull()

    const migrated = mergeHydratedConversation(candidate, [], [])

    const update = preSendMetaUpdate(migrated)
    expect(update).toEqual({
      session_id: 'console-1',
      metadata: {
        surface: 'console',
        model: 'provider::model',
        parent_session_id: 'console-parent',
        function_call_id: 'call-1',
        depth: 2,
        spawned_by: 'agent',
        foreign: { keep: true },
        skills: ['review'],
      },
    })
    expect(JSON.stringify(update)).not.toContain('legacy body')
    expect(JSON.stringify(migrated)).not.toContain('legacy body')
    expect(preSendMetaUpdate({ ...migrated, draft: true })).toBeNull()
    expect(preSendMetaUpdate({ ...migrated, started: true })).toBeNull()
  })

  it('finalizes delayed legacy metadata after empty hydration already completed', () => {
    const hydratedEmpty = mergeHydratedConversation(
      conversation({ started: false }),
      [],
      [],
    )
    const migrated = mergeConversationMeta(
      hydratedEmpty,
      sessionMeta({
        metadata: {
          foreign: 'preserved',
          system_prompt: {
            choice: 'default',
            strategy: 'enrich',
            addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
          },
        },
      }),
    )

    expect(migrated.skills).toEqual(['review'])
    expect(migrated.systemPrompt?.addons).toEqual([])
    expect(preSendMetaUpdate(migrated)).toEqual({
      session_id: 'console-1',
      metadata: {
        foreign: 'preserved',
        surface: 'console',
        skills: ['review'],
      },
    })
  })

  it('retains confirmed-empty state when the bodyless set-meta event arrives before write cleanup', () => {
    const legacyMetadata = {
      foreign: 'preserved',
      system_prompt: {
        choice: 'default',
        strategy: 'enrich',
        addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
      },
    }
    const ready = mergeHydratedConversation(
      mergeConversationMeta(
        undefined,
        sessionMeta({ metadata: legacyMetadata }),
      ),
      [],
      [],
    )

    const bodylessEvent = mergeConversationMeta(
      ready,
      sessionMeta({
        metadata: { foreign: 'preserved', skills: ['review'] },
      }),
    )
    expect(preSendMetaUpdate(bodylessEvent)).toBeNull()

    const staleSnapshot = mergeConversationMeta(
      bodylessEvent,
      sessionMeta({ metadata: legacyMetadata }),
    )
    expect(staleSnapshot.systemPrompt?.addons).toEqual([])
    expect(preSendMetaUpdate(staleSnapshot)).toEqual({
      session_id: 'console-1',
      metadata: {
        foreign: 'preserved',
        surface: 'console',
        skills: ['review'],
      },
    })
  })

  it('rebuilds every Console-owned field from the current ready conversation', () => {
    const ready = mergeHydratedConversation(
      mergeConversationMeta(
        undefined,
        sessionMeta({
          metadata: {
            surface: 'legacy-surface',
            model: 'provider::old',
            title_manual: true,
            fs_scope: { root: '/old' },
            memory_bank: 'old-bank',
            parent_session_id: 'console-parent',
            foreign: { keep: true },
            system_prompt: {
              choice: 'default',
              strategy: 'enrich',
              addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
            },
          },
        }),
      ),
      [],
      [],
    )
    const current = applyConversationMetadataPatch(
      ready,
      {
        title: 'renamed',
        titleManual: false,
        model: 'provider::new',
        workingDir: null,
        memoryBank: null,
        systemPrompt: {
          choice: { named: 'pirate' },
          strategy: 'override',
          namedBody: 'Arr.',
          customText: '',
          addons: [],
        },
        skills: ['release'],
      },
      3_000,
    )
    const afterEvent = mergeConversationMeta(
      current,
      sessionMeta({
        title: 'stale title',
        metadata: {
          surface: 'console',
          model: 'provider::old',
          title_manual: true,
          fs_scope: { root: '/old' },
          memory_bank: 'old-bank',
          parent_session_id: 'console-parent',
          foreign: { keep: true },
          skills: ['review'],
        },
      }),
    )

    expect(afterEvent).toMatchObject({
      title: 'renamed',
      titleManual: false,
      model: 'provider::new',
      workingDir: null,
      memoryBank: null,
      skills: ['release'],
    })
    expect(preSendMetaUpdate(afterEvent)).toEqual({
      session_id: 'console-1',
      metadata: {
        surface: 'console',
        model: 'provider::new',
        parent_session_id: 'console-parent',
        foreign: { keep: true },
        system_prompt: {
          choice: { named: 'pirate' },
          strategy: 'override',
          named_body: 'Arr.',
        },
        skills: ['release'],
      },
    })
  })

  it.each([
    { label: 'latest subset', selection: ['release'], skills: ['release'] },
    { label: 'explicit All', selection: undefined, skills: undefined },
  ])(
    'keeps $label through candidate picker, meta event, and empty hydration',
    ({ selection, skills }) => {
      const legacyMetadata = {
        surface: 'console',
        parent_session_id: 'console-parent',
        foreign: { keep: true },
        system_prompt: {
          choice: 'default',
          strategy: 'enrich',
          addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
        },
      }
      const candidate = mergeConversationMeta(
        undefined,
        sessionMeta({ metadata: legacyMetadata }),
      )
      const picked = applyConversationMetadataPatch(
        candidate,
        { skills: selection },
        3_000,
      )
      const afterEvent = mergeConversationMeta(
        picked,
        sessionMeta({
          metadata: {
            surface: 'console',
            skills: ['stale'],
          },
        }),
      )
      expect(afterEvent.systemPrompt?.addons).toEqual([
        { kind: 'skill', name: 'review', body: 'legacy body' },
      ])
      const migrated = mergeHydratedConversation(afterEvent, [], [])

      expect(preSendMetaUpdate(migrated)).toEqual({
        session_id: 'console-1',
        metadata: {
          surface: 'console',
          parent_session_id: 'console-parent',
          foreign: { keep: true },
          ...(skills ? { skills } : {}),
        },
      })
    },
  )

  it.each([
    { label: 'latest subset', selection: ['release'], skills: ['release'] },
    { label: 'explicit All', selection: undefined, skills: undefined },
  ])(
    'keeps $label through ready picker, meta event, and immediate pre-send',
    ({ selection, skills }) => {
      const legacyMetadata = {
        surface: 'console',
        parent_session_id: 'console-parent',
        foreign: { keep: true },
        system_prompt: {
          choice: 'default',
          strategy: 'enrich',
          addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
        },
      }
      const ready = mergeHydratedConversation(
        mergeConversationMeta(
          undefined,
          sessionMeta({ metadata: legacyMetadata }),
        ),
        [],
        [],
      )
      const picked = applyConversationMetadataPatch(
        ready,
        { skills: selection },
        3_000,
      )
      expect(preSendMetaUpdate(picked)?.metadata.skills).toEqual(skills)

      const afterEvent = mergeConversationMeta(
        picked,
        sessionMeta({
          metadata: {
            surface: 'console',
            skills: ['stale'],
          },
        }),
      )

      expect(preSendMetaUpdate(afterEvent)).toEqual({
        session_id: 'console-1',
        metadata: {
          surface: 'console',
          parent_session_id: 'console-parent',
          foreign: { keep: true },
          ...(skills ? { skills } : {}),
        },
      })
    },
  )

  it.each([
    { label: 'explicit All', selection: undefined, selected: undefined },
    {
      label: 'latest subset',
      selection: ['release'],
      selected: ['release'],
    },
  ])(
    'keeps $label and current metadata through ack, user-only start, and a delayed candidate event',
    ({ selection, selected }) => {
      const legacyMetadata = {
        surface: 'console',
        model: 'provider::old',
        parent_session_id: 'console-parent',
        function_call_id: 'call-1',
        depth: 2,
        spawned_by: 'agent',
        foreign: { keep: true },
        system_prompt: {
          choice: 'default',
          strategy: 'enrich',
          addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
        },
      }
      const ready = mergeHydratedConversation(
        applyConversationMetadataPatch(
          mergeConversationMeta(
            undefined,
            sessionMeta({ metadata: legacyMetadata }),
          ),
          { model: 'provider::new', skills: selection },
          3_000,
        ),
        [],
        [],
      )
      const pendingEdits = ready.legacySkillMigration?.edits
      const acknowledged = completePreSendMetaUpdate(ready, pendingEdits)

      expect(acknowledged.legacySkillMigration).toMatchObject({
        state: 'empty',
        edits: { model: 'provider::new' },
      })
      expect(
        Object.hasOwn(acknowledged.legacySkillMigration?.edits ?? {}, 'skills'),
      ).toBe(true)
      expect(preSendMetaUpdate(acknowledged)).toBeNull()

      const userOnly = markDurableStarted(acknowledged, false)
      expect(userOnly.started).toBe(true)
      expect(userOnly.legacySkillMigration).toMatchObject({ state: 'empty' })

      const delayed = mergeConversationMeta(
        userOnly,
        sessionMeta({
          metadata: {
            surface: 'console',
            model: 'provider::old',
            system_prompt: legacyMetadata.system_prompt,
          },
        }),
      )

      expect(delayed).toMatchObject({
        started: true,
        model: 'provider::new',
        skills: selected,
      })
      expect(delayed.systemPrompt?.addons).toEqual([])
      expect(
        skillSelectionForSend(delayed.skills, {
          turnEstablished: false,
          willQueue: false,
        }),
      ).toEqual(selected)
      expect(metadataForWrite(delayed)).toEqual({
        surface: 'console',
        model: 'provider::new',
        parent_session_id: 'console-parent',
        function_call_id: 'call-1',
        depth: 2,
        spawned_by: 'agent',
        foreign: { keep: true },
        ...(selected ? { skills: selected } : {}),
      })

      const assistantStarted = markDurableStarted(delayed, true)
      expect(assistantStarted.started).toBe(true)
      expect(assistantStarted.legacySkillMigration).toMatchObject({
        state: 'ready',
      })
    },
  )

  it.each([
    { label: 'explicit All', selection: undefined, selected: undefined },
    {
      label: 'latest subset',
      selection: ['release'],
      selected: ['release'],
    },
  ])(
    'keeps acknowledged $label and metadata through assistant evidence and a delayed candidate event',
    ({ selection, selected }) => {
      const legacyMetadata = {
        surface: 'console',
        model: 'provider::old',
        parent_session_id: 'console-parent',
        function_call_id: 'call-1',
        depth: 2,
        spawned_by: 'agent',
        foreign: { keep: true },
        system_prompt: {
          choice: 'default',
          strategy: 'enrich',
          addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
        },
      }
      const ready = mergeHydratedConversation(
        applyConversationMetadataPatch(
          mergeConversationMeta(
            undefined,
            sessionMeta({ metadata: legacyMetadata }),
          ),
          { model: 'provider::new', skills: selection },
          3_000,
        ),
        [],
        [],
      )
      const acknowledged = completePreSendMetaUpdate(
        ready,
        ready.legacySkillMigration?.edits,
      )

      const assistantStarted = markDurableStarted(acknowledged, true)
      expect(assistantStarted.legacySkillMigration).toMatchObject({
        state: 'empty',
      })

      const delayed = mergeConversationMeta(
        assistantStarted,
        sessionMeta({
          message_count: 1,
          metadata: {
            surface: 'console',
            model: 'provider::old',
            system_prompt: legacyMetadata.system_prompt,
          },
        }),
      )
      const edited = applyConversationMetadataPatch(
        delayed,
        { memoryBank: 'current-bank' },
        4_000,
      )

      expect(edited).toMatchObject({
        started: true,
        model: 'provider::new',
        memoryBank: 'current-bank',
        skills: selected,
      })
      expect(edited.systemPrompt?.addons).toEqual([])
      expect(metadataForWrite(edited)).toEqual({
        surface: 'console',
        model: 'provider::new',
        memory_bank: 'current-bank',
        parent_session_id: 'console-parent',
        function_call_id: 'call-1',
        depth: 2,
        spawned_by: 'agent',
        foreign: { keep: true },
        ...(selected ? { skills: selected } : {}),
      })
    },
  )

  it('clears an unconfirmed legacy candidate when assistant evidence arrives', () => {
    const candidate = mergeConversationMeta(
      undefined,
      sessionMeta({
        metadata: {
          surface: 'console',
          system_prompt: {
            choice: 'default',
            strategy: 'enrich',
            addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
          },
        },
      }),
    )

    const established = markDurableStarted(candidate, true)

    expect(established.started).toBe(true)
    expect(established.legacySkillMigration).toBeUndefined()
    expect(established.skills).toBeUndefined()
    expect(established.systemPrompt?.addons).toEqual([
      { kind: 'skill', name: 'review', body: 'legacy body' },
    ])
  })

  it('uses the preserved metadata base for ordinary writes after migration acknowledgment', () => {
    const ready = mergeHydratedConversation(
      mergeConversationMeta(
        undefined,
        sessionMeta({
          metadata: {
            surface: 'console',
            model: 'provider::model',
            parent_session_id: 'console-parent',
            function_call_id: 'call-1',
            depth: 2,
            spawned_by: 'agent',
            foreign: { keep: true },
            system_prompt: {
              choice: 'default',
              strategy: 'enrich',
              addons: [{ kind: 'skill', name: 'review', body: 'legacy body' }],
            },
          },
        }),
      ),
      [],
      [],
    )
    const acknowledged = completePreSendMetaUpdate(
      ready,
      ready.legacySkillMigration?.edits,
    )
    const edited = applyConversationMetadataPatch(
      acknowledged,
      { memoryBank: 'current-bank' },
      3_000,
    )

    expect(metadataForWrite(edited)).toEqual({
      surface: 'console',
      model: 'provider::model',
      memory_bank: 'current-bank',
      parent_session_id: 'console-parent',
      function_call_id: 'call-1',
      depth: 2,
      spawned_by: 'agent',
      foreign: { keep: true },
      skills: ['review'],
    })
  })
})

describe('resolveActiveConversationId', () => {
  it('keeps a pending select until that session appears in the list', () => {
    const waiting = resolveActiveConversationId({
      conversationIds: ['draft'],
      activeId: 'draft',
      pendingSelectId: 'worker-session',
    })
    expect(waiting).toEqual({
      activeId: 'worker-session',
      pendingSelectId: 'worker-session',
    })

    const arrived = resolveActiveConversationId({
      conversationIds: ['worker-session', 'draft'],
      activeId: 'draft',
      pendingSelectId: 'worker-session',
    })
    expect(arrived).toEqual({
      activeId: 'worker-session',
      pendingSelectId: null,
    })
  })

  it('falls back to the first conversation when nothing is pending or active', () => {
    expect(
      resolveActiveConversationId({
        conversationIds: ['a', 'b'],
        activeId: 'gone',
        pendingSelectId: null,
      }),
    ).toEqual({ activeId: 'a', pendingSelectId: null })
  })
})

describe('blankDraft', () => {
  const sent = conversation({
    id: 'sent',
    draft: true,
    messages: [
      { id: 'm1', role: 'user', content: 'sent', createdAt: 1 },
    ] as Conversation['messages'],
  })
  const real = conversation({ id: 'real', draft: false, messages: [] })
  const older = conversation({ id: 'older', draft: true, messages: [] })
  const typed = conversation({
    id: 'typed',
    draft: true,
    messages: [],
    draftText: 'half a thought',
  })

  const isWritten = (c: Conversation) => Boolean(c.draftText)

  it('reuses an empty draft and leaves a written one alone', () => {
    expect(blankDraft([real, typed, older], 'typed', isWritten)?.id).toBe(
      'older',
    )
    expect(blankDraft([real, typed], 'typed', isWritten)).toBeUndefined()
  })

  it("never takes a page's own column for the new chat", () => {
    const placed = conversation({
      id: 'placed',
      draft: true,
      messages: [],
      placedDraft: true,
    })
    expect(blankDraft([placed], 'placed', () => false)).toBeUndefined()
  })

  it('prefers the draft in front of you', () => {
    const other = conversation({ id: 'other', draft: true, messages: [] })
    expect(blankDraft([other, older], 'older', isWritten)?.id).toBe('older')
  })

  it('hands back one that only says its message was not sent', () => {
    const told = conversation({
      id: 'told',
      draft: true,
      messages: [
        { id: 'n1', role: 'system', content: 'not sent', createdAt: 1 },
      ] as Conversation['messages'],
    })
    expect(blankDraft([real, told, older], 'real', isWritten)?.id).toBe('told')
  })

  it('never hands back a real session or a draft mid-send', () => {
    expect(blankDraft([sent, real], 'real', isWritten)).toBeUndefined()
  })
})

describe('queued completion bell', () => {
  it('replays a root completion after session metadata resolves hierarchy', () => {
    const event: StatusChangedEvent = {
      session_id: 'console-1',
      status: 'done',
      previous_status: 'working',
      timestamp: 3_000,
    }
    const stub = conversation({
      status: 'working',
      hierarchyResolved: false,
      serverStatusUpdatedAt: 2_000,
    })

    expect(shouldQueueCompletionBell(event, stub)).toBe(true)
    const terminal = applyConversationStatusEvent(stub, event)
    const resolved = mergeConversationMeta(
      terminal,
      sessionMeta({ status: 'done', updated_at: 3_000, metadata: {} }),
    )
    const beforeTerminal = conversationBeforeQueuedCompletion(resolved, {
      event,
      previousConversation: stub,
    })

    expect(beforeTerminal.status).toBe('working')
    expect(beforeTerminal.serverStatusUpdatedAt).toBe(2_000)
    expect(shouldRingCompletionBell(event, beforeTerminal)).toBe(true)
  })

  it('drops a queued completion when metadata resolves a child session', () => {
    const event: StatusChangedEvent = {
      session_id: 'console-1',
      status: 'error',
      previous_status: 'working',
      timestamp: 3_000,
    }
    const stub = conversation({
      status: 'working',
      hierarchyResolved: false,
      serverStatusUpdatedAt: 2_000,
    })
    const terminal = applyConversationStatusEvent(stub, event)
    const resolved = mergeConversationMeta(
      terminal,
      sessionMeta({
        status: 'error',
        updated_at: 3_000,
        metadata: { parent_session_id: 'root', depth: 1 },
      }),
    )

    expect(
      shouldRingCompletionBell(
        event,
        conversationBeforeQueuedCompletion(resolved, {
          event,
          previousConversation: stub,
        }),
      ),
    ).toBe(false)
  })
})

it('cancels a queued completion when a newer status restarts the session', () => {
  const completed: StatusChangedEvent = {
    session_id: 'console-1',
    status: 'done',
    previous_status: 'working',
    timestamp: 3_000,
  }
  const pending = pendingCompletionBellAfterStatus(
    undefined,
    completed,
    conversation({ status: 'working', hierarchyResolved: false }),
  )
  const restarted: StatusChangedEvent = {
    session_id: 'console-1',
    status: 'working',
    previous_status: 'done',
    timestamp: 4_000,
  }

  expect(
    pendingCompletionBellAfterStatus(
      pending,
      restarted,
      conversation({ status: 'done', hierarchyResolved: false }),
    ),
  ).toBeUndefined()
})

it('does not replace a queued completion with an older delivery', () => {
  const latest: StatusChangedEvent = {
    session_id: 'console-1',
    status: 'error',
    previous_status: 'working',
    timestamp: 4_000,
  }
  const pending = pendingCompletionBellAfterStatus(
    undefined,
    latest,
    conversation({ status: 'working', hierarchyResolved: false }),
  )
  const stale: StatusChangedEvent = {
    session_id: 'console-1',
    status: 'working',
    previous_status: 'idle',
    timestamp: 3_000,
  }

  expect(
    pendingCompletionBellAfterStatus(
      pending,
      stale,
      conversation({ status: 'error', hierarchyResolved: false }),
    ),
  ).toBe(pending)
})

it('drops a queued completion when authoritative metadata has restarted', () => {
  const event: StatusChangedEvent = {
    session_id: 'console-1',
    status: 'done',
    previous_status: 'working',
    timestamp: 3_000,
  }
  const pending = pendingCompletionBellAfterStatus(
    undefined,
    event,
    conversation({ status: 'working', hierarchyResolved: false }),
  )

  expect(pending).toBeDefined()
  if (!pending) throw new Error('expected a queued completion')
  expect(
    shouldReplayQueuedCompletion(
      pending,
      sessionMeta({ status: 'working', updated_at: 4_000 }),
    ),
  ).toBe(false)
})

describe('generic read-only conversation', () => {
  it('preserves source metadata on rename and refuses workspace/model edits', () => {
    const imported = mergeConversationMeta(undefined, {
      session_id: 'imported',
      title: 'Source title',
      description: '',
      status: 'idle',
      created_at: 1,
      updated_at: 2,
      message_count: 1,
      metadata: {
        read_only: true,
        external_source: 'codex',
        external_session_id: 'source-id',
        source_cwd: '/original',
      },
    })
    expect(imported.workingDir).toBeNull()
    expect(
      applyConversationMetadataPatch(imported, { workingDir: '/different' }),
    ).toBe(imported)
    expect(
      applyConversationMetadataPatch(imported, { model: 'provider::model' }),
    ).toBe(imported)
    const renamed = applyConversationMetadataPatch(imported, {
      title: 'Local title',
      titleManual: true,
    })
    expect(renamed.title).toBe('Local title')
    expect(metadataFor(renamed)).toMatchObject(imported.sessionMetadata ?? {})
  })
})

it('keeps imported provenance separate while allowing normal session edits', () => {
  const imported = mergeConversationMeta(
    undefined,
    sessionMeta({
      metadata: {
        external_source: 'claude-code',
        external_session_id: 'source',
        source_cwd: '/source',
      },
      message_count: 3,
    }),
  )
  expect(imported.model).toBeNull()
  expect(imported.workingDir).toBeNull()
  const configured = applyConversationMetadataPatch(imported, {
    model: 'ade::chosen',
    workingDir: '/ade',
  })
  expect(configured.model).toBe('ade::chosen')
  expect(configured.workingDir).toBe('/ade')
  expect(metadataFor(configured)).toMatchObject({
    external_source: 'claude-code',
    source_cwd: '/source',
    fs_scope: { root: '/ade' },
  })
})

describe('startingModel', () => {
  const sonnet = 'claude-code::claude-code/claude-sonnet-5-5'
  const opus = 'claude-code::claude-code/claude-opus-5-5'
  const gone = 'openai::gpt-old'
  const valid = new Set([sonnet, opus])

  it("keeps the person's last pick while the catalog offers it", () => {
    expect(startingModel(opus, valid, sonnet, sonnet)).toBe(opus)
  })

  it('trusts the last pick before the catalog is known', () => {
    expect(startingModel(gone, null, sonnet, null)).toBe(gone)
  })

  it("skips a missing pick for the provider default, then the router's first model", () => {
    expect(startingModel(gone, valid, opus, sonnet)).toBe(opus)
    expect(startingModel(gone, valid, null, sonnet)).toBe(sonnet)
    expect(startingModel(null, valid, null, sonnet)).toBe(sonnet)
  })
})

describe('harnessStartingModel', () => {
  const keys = ['acp-a/one', 'acp-a/two']

  it('starts on the last pick when this harness lists it', () => {
    expect(
      harnessStartingModel('acp-a', 'acp-a', 'acp-a/two', keys, 'acp-a/one'),
    ).toBe('acp-a/two')
  })

  it("falls back to the harness's default, then its first model", () => {
    expect(
      harnessStartingModel('acp-a', 'acp-a', 'iii/x', keys, 'acp-a/two'),
    ).toBe('acp-a/two')
    expect(harnessStartingModel('acp-a', 'acp-a', 'iii/x', keys, null)).toBe(
      'acp-a/one',
    )
  })

  it('never picks from a list read for another harness, or outside the list', () => {
    expect(
      harnessStartingModel('acp-a', 'acp-b', null, keys, 'acp-a/one'),
    ).toBeNull()
    expect(harnessStartingModel('acp-a', 'acp-a', 'iii/x', [], null)).toBeNull()
  })
})

describe('archived conversations (chat-archive §1, §7)', () => {
  it('reads the mark as a number only', () => {
    expect(isArchivedMetadata({ archived_at: 1_795_000_000_000 })).toBe(true)
    expect(isArchivedMetadata({ archived_at: null })).toBe(false)
    expect(isArchivedMetadata({ archived_at: 'yesterday' })).toBe(false)
    expect(isArchivedMetadata({})).toBe(false)
    expect(isArchivedMetadata(undefined)).toBe(false)
  })

  it('hides a conversation from the sidebar with its sub-agents and side chats only, and keeps the records', () => {
    const k = emptyArchiveKnowledge()
    k.roots.add('root')
    const list = [
      conversation({ id: 'root' }),
      conversation({ id: 'sub', parentId: 'root' }),
      conversation({ id: 'subsub', parentId: 'sub' }),
      conversation({ id: 'side', sessionMetadata: { side_chat_of: 'root' } }),
      conversation({ id: 'other' }),
      conversation({ id: 'other-sub', parentId: 'other' }),
      conversation({ id: 'loop-a', parentId: 'loop-b' }),
      conversation({ id: 'loop-b', parentId: 'loop-a' }),
      conversation({ id: 'draft', draft: true, parentId: 'root' }),
    ]
    expect(visibleConversations(list, k).map((c) => c.id)).toEqual([
      'other',
      'other-sub',
      'loop-a',
      'loop-b',
      'draft',
    ])
    // PR review (CodeRabbit 4924155926): a grandchild whose parent this
    // client does not hold goes too, by root_session_id or by the links
    // seen.
    const grandchildren = [
      conversation({
        id: 'by-root-id',
        sessionMetadata: {
          parent_session_id: 'uncached-parent',
          root_session_id: 'root',
        },
      }),
      conversation({
        id: 'by-links',
        sessionMetadata: { side_chat_of: 'uncached-sub' },
      }),
      conversation({
        id: 'elsewhere',
        sessionMetadata: { parent_session_id: 'uncached-other' },
      }),
    ]
    rememberParentLink(k, 'uncached-sub', { parent_session_id: 'root' })
    expect(visibleConversations(grandchildren, k).map((c) => c.id)).toEqual([
      'elsewhere',
    ])
    // Nothing archived: the same array.
    expect(visibleConversations(list, emptyArchiveKnowledge())).toBe(list)
  })
})

describe('what a client knows of archived conversations (chat-archive review E-H)', () => {
  const knowledge = (roots: string[], parents: Record<string, string> = {}) => {
    const k = emptyArchiveKnowledge()
    for (const root of roots) k.roots.add(root)
    for (const [child, parent] of Object.entries(parents))
      k.parents.set(child, parent)
    return k
  }

  it('reads a parent link from parent_session_id, else side_chat_of, never an empty one', () => {
    expect(
      parentSessionIdOf({ parent_session_id: 'p', side_chat_of: 's' }),
    ).toBe('p')
    expect(
      parentSessionIdOf({ parent_session_id: '', side_chat_of: 's' }),
    ).toBe('s')
    expect(
      parentSessionIdOf({ parent_session_id: '', side_chat_of: '' }),
    ).toBeUndefined()
    expect(parentSessionIdOf(undefined)).toBeUndefined()
    const k = emptyArchiveKnowledge()
    rememberParentLink(k, 'c', { parent_session_id: '' })
    expect(k.parents.size).toBe(0)
  })

  it('finds an archived root through root_session_id, the metadata or the links seen', () => {
    const k = knowledge(['root'], {
      sub: 'root',
      subsub: 'sub',
      a: 'b',
      b: 'a',
    })
    expect(inArchivedTree(k, 'root')).toBe(true)
    expect(inArchivedTree(k, 'x', { root_session_id: 'root' })).toBe(true)
    expect(inArchivedTree(k, 'x', { side_chat_of: 'subsub' })).toBe(true)
    // No metadata: the link this client saw for the session itself.
    expect(inArchivedTree(k, 'subsub')).toBe(true)
    // Given metadata wins over an older link.
    expect(inArchivedTree(k, 'subsub', { parent_session_id: 'other' })).toBe(
      false,
    )
    // A cycle ends the walk.
    expect(inArchivedTree(k, 'a')).toBe(false)
    expect(inArchivedTree(k, 'lone', {})).toBe(false)
  })

  it("orders a root's events: older is stale, same time same state is no news, same time other state is a tie", () => {
    const k = emptyArchiveKnowledge()
    expect(applyArchiveEvent(k, 'root', true, 100)).toBe('changed')
    expect(k.roots.has('root')).toBe(true)
    const news = k.newsAt.get('root')
    // An Undo's unarchive, delivered before its archive: older, ignored.
    expect(applyArchiveEvent(k, 'root', false, 50)).toBe('stale')
    // A redelivery: no news, so it holds no read back.
    expect(applyArchiveEvent(k, 'root', true, 100)).toBe('same')
    expect(k.newsAt.get('root')).toBe(news)
    // The other state in the same millisecond cannot be ordered.
    expect(applyArchiveEvent(k, 'root', false, 100)).toBe('tie')
    expect(k.roots.has('root')).toBe(true)
    expect(k.newsAt.get('root')).toBeGreaterThan(news ?? 0)
    // A third event at that time, back to the first state: a tie again.
    expect(applyArchiveEvent(k, 'root', true, 100)).toBe('tie')
    // Newer: news even when the state stays.
    const before = k.newsAt.get('root') ?? 0
    expect(applyArchiveEvent(k, 'root', true, 150)).toBe('same')
    expect(k.newsAt.get('root')).toBeGreaterThan(before)
    expect(applyArchiveEvent(k, 'root', false, 200)).toBe('changed')
    expect(k.roots.has('root')).toBe(false)
  })

  it('lets a read apply only when no news came during it, and the newest read win', () => {
    const k = emptyArchiveKnowledge()
    applyArchiveEvent(k, 'root', true, 100)
    // Begun before the event's news: ignored.
    expect(applyArchiveRead(k, 'root', false, 0)).toBe(false)
    expect(k.roots.has('root')).toBe(true)
    const older = archiveReadBegins(k)
    const newer = archiveReadBegins(k)
    expect(applyArchiveRead(k, 'root', false, newer)).toBe(true)
    expect(k.roots.has('root')).toBe(false)
    // The read begun first answers last: the newer one already applied.
    expect(applyArchiveRead(k, 'root', true, older)).toBe(false)
    expect(k.roots.has('root')).toBe(false)
  })

  // PR review (CodeRabbit 4924192089, on 4923816922): a tie's read that
  // answers after another event of the same millisecond is not applied.
  it('drops a tie read that another same-time event overtook', () => {
    const k = emptyArchiveKnowledge()
    applyArchiveEvent(k, 'root', false, 100)
    expect(applyArchiveEvent(k, 'root', true, 100)).toBe('tie')
    const firstRead = archiveReadBegins(k)
    expect(applyArchiveEvent(k, 'root', false, 100)).toBe('tie')
    const secondRead = archiveReadBegins(k)
    // The first read saw the archive (served before the second unarchive).
    expect(applyArchiveRead(k, 'root', true, firstRead)).toBe(false)
    expect(k.roots.has('root')).toBe(false)
    expect(applyArchiveRead(k, 'root', false, secondRead)).toBe(false)
    expect(k.roots.has('root')).toBe(false)
  })

  it('brings back a remembered archive a list contradicts, unless news came during the list', () => {
    // Review (CodeRabbit 4923816882): an unarchive missed while offline.
    const k = emptyArchiveKnowledge()
    applyArchiveEvent(k, 'missed-unarchive', true, 100)
    applyArchiveEvent(k, 'archived-during-the-list', true, 100)
    applyArchiveEvent(k, 'redelivered', true, 100)
    applyArchiveEvent(k, 'not-listed', true, 100)
    const began = archiveReadBegins(k)
    applyArchiveEvent(k, 'archived-during-the-list', true, 300)
    // PR review (CodeRabbit 4924155918): a redelivered archive is no news.
    expect(applyArchiveEvent(k, 'redelivered', true, 100)).toBe('same')
    const listed = [
      sessionMeta({ session_id: 'missed-unarchive' }),
      sessionMeta({ session_id: 'archived-during-the-list' }),
      sessionMeta({ session_id: 'redelivered' }),
      sessionMeta({
        session_id: 'sub',
        metadata: { parent_session_id: 'missed-unarchive' },
      }),
    ]
    expect(reconcileListedArchives(k, listed, began)).toEqual([
      'missed-unarchive',
      'redelivered',
    ])
    expect([...k.roots].sort()).toEqual([
      'archived-during-the-list',
      'not-listed',
    ])
    expect(
      visibleConversations(mergeSessionListSnapshot([], listed), k).map(
        (c) => c.id,
      ),
    ).toEqual(['missed-unarchive', 'redelivered', 'sub'])
  })

  it('reads again what a reconnect page left out, every candidate over successive passes', () => {
    // PR review (CodeRabbit 4923816893, 4924155908): a page omits a row for
    // an archive, a delete or paging alike, and never returns an archived
    // root; each is read, a bounded batch per pass.
    const k = emptyArchiveKnowledge()
    k.roots.add('archived-root')
    k.roots.add('listed-root')
    const rows = [
      conversation({ id: 'listed' }),
      conversation({ id: 'omitted' }),
      conversation({ id: 'exact' }),
      conversation({ id: 'omitted-sub', parentId: 'omitted' }),
      conversation({ id: 'hidden-sub', parentId: 'archived-root' }),
      conversation({ id: 'draft', draft: true }),
    ]
    expect(
      revalidationCandidates(
        rows,
        k,
        new Set(['listed', 'listed-root']),
        new Set(['exact']),
      ),
    ).toEqual(['archived-root', 'omitted', 'omitted-sub'])

    const many = Array.from(
      { length: 120 },
      (_, i) => `r${String(i).padStart(3, '0')}`,
    )
    const read = new Set<string>()
    let after: string | null = null
    for (let pass = 0; pass < 3; pass++) {
      const batch = nextRevalidationBatch(many, after)
      expect(batch.ids.length).toBe(50)
      for (const id of batch.ids) read.add(id)
      after = batch.after
    }
    expect(read.size).toBe(120)
    expect(nextRevalidationBatch([], null)).toEqual({ ids: [], after: null })
    expect(nextRevalidationBatch(['a', 'b'], 'a').ids).toEqual(['b', 'a'])
  })

  // PR review (CodeRabbit 4924475659): a side chat kept as a conversation
  // of its own loses its link, and an older read does not bring it back.
  it('drops a link when the metadata names no parent, unless the read predates news', () => {
    const k = emptyArchiveKnowledge()
    k.roots.add('root')
    const before = archiveReadBegins(k)
    rememberParentLink(k, 'side', { side_chat_of: 'root' })
    expect(inArchivedTree(k, 'side')).toBe(true)
    // The keep: the side chat's event names no parent, newer than the read.
    expect(applyArchiveEvent(k, 'side', false, 200)).toBe('same')
    rememberParentLink(k, 'side', {})
    expect(k.parents.has('side')).toBe(false)
    expect(inArchivedTree(k, 'side')).toBe(false)
    // A read begun before the keep answers late: ignored.
    rememberParentLink(k, 'side', { side_chat_of: 'root' }, before)
    expect(k.parents.has('side')).toBe(false)
    // Metadata read for a session is its own word: no stale link behind it.
    k.parents.set('side', 'root')
    expect(inArchivedTree(k, 'side', {})).toBe(false)
    // Nothing read: the link seen stands.
    rememberParentLink(k, 'side', undefined)
    expect(inArchivedTree(k, 'side')).toBe(true)
  })

  // PR review (CodeRabbit 4924475664): a grandchild whose parent the page
  // left out is still in its tree, by root_session_id or by a known link.
  it('picks a tree out of a partial page with the links already known', () => {
    const page = [
      sessionMeta({
        session_id: 'by-root-id',
        metadata: { parent_session_id: 'gone-sub', root_session_id: 'root' },
      }),
      sessionMeta({
        session_id: 'by-known-link',
        metadata: { side_chat_of: 'held-sub' },
      }),
      sessionMeta({
        session_id: 'elsewhere',
        metadata: { parent_session_id: 'other' },
      }),
    ]
    expect(metasInTree(page, 'root').map((m) => m.session_id)).toEqual([
      'by-root-id',
    ])
    expect(
      metasInTree(page, 'root', new Map([['held-sub', 'root']])).map(
        (m) => m.session_id,
      ),
    ).toEqual(['by-root-id', 'by-known-link'])
  })

  it('picks a tree out of a list: the root, its sub-agents and side chats', () => {
    const metas = [
      sessionMeta({ session_id: 'root' }),
      sessionMeta({
        session_id: 'sub',
        metadata: { parent_session_id: 'root' },
      }),
      sessionMeta({ session_id: 'side', metadata: { side_chat_of: 'sub' } }),
      sessionMeta({ session_id: 'other' }),
      sessionMeta({
        session_id: 'loop',
        metadata: { parent_session_id: 'loop' },
      }),
    ]
    expect(metasInTree(metas, 'root').map((m) => m.session_id)).toEqual([
      'root',
      'sub',
      'side',
    ])
  })

  it('reads up the chain to an archived root, and stops at a listed parent', async () => {
    const stored: Record<string, SessionMeta> = {
      mid: sessionMeta({
        session_id: 'mid',
        metadata: { parent_session_id: 'top' },
      }),
      top: sessionMeta({ session_id: 'top', metadata: { archived_at: 5 } }),
    }
    const read = async (sessionId: string) => stored[sessionId] ?? null
    const leaf = sessionMeta({
      session_id: 'leaf',
      metadata: { parent_session_id: 'mid' },
    })
    const k = emptyArchiveKnowledge()
    await readArchivedAncestry(k, leaf, new Set(), read, archiveReadBegins(k))
    expect(k.roots.has('top')).toBe(true)
    expect(inArchivedTree(k, 'leaf', leaf.metadata)).toBe(true)

    const listedParent = emptyArchiveKnowledge()
    let reads = 0
    await readArchivedAncestry(
      listedParent,
      leaf,
      new Set(['mid']),
      async (sid) => {
        reads += 1
        return read(sid)
      },
      archiveReadBegins(listedParent),
    )
    expect(reads).toBe(0)
    expect(inArchivedTree(listedParent, 'leaf', leaf.metadata)).toBe(false)
  })

  it('merges a list snapshot of an archived tree into records the sidebar hides', () => {
    const k = knowledge(['root'])
    const merged = mergeSessionListSnapshot(
      [],
      [
        sessionMeta({ session_id: 'root' }),
        sessionMeta({
          session_id: 'sub',
          metadata: { parent_session_id: 'root' },
        }),
        sessionMeta({ session_id: 'other' }),
      ],
    )
    expect(merged.map((c) => c.id)).toEqual(['root', 'sub', 'other'])
    expect(visibleConversations(merged, k).map((c) => c.id)).toEqual(['other'])
  })
})
