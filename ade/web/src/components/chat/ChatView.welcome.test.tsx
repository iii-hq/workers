import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import type { Conversation } from '@/types/chat'
import { ChatView } from './ChatView'

// No conversations provider unless a test installs one.
const ctx = vi.hoisted(() => ({ value: null as unknown }))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ctx.value,
}))

const base: Conversation = {
  id: 'c1',
  title: 'New chat',
  model: null,
  hydrated: true,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
}

function render(session: Conversation) {
  const mutate = vi.fn()
  return renderToStaticMarkup(
    <TooltipProvider>
      <ChatView
        conversation={session}
        backend={{ id: 'mock' } as ChatBackend}
        modelOptions={[]}
        catalogLoading={false}
        onUpdateModel={mutate}
        onUpdateThinkingLevel={mutate}
        onUpdateWorkingDir={mutate}
        onAppendMessage={mutate}
        onPatchMessage={mutate}
        onCompactConversation={mutate}
      />
    </TooltipProvider>,
  )
}

describe('the welcome screen', () => {
  it('greets a draft chat', () => {
    expect(render({ ...base, draft: true })).toContain('data-welcome="true"')
  })

  it('greets an opened session that never started', () => {
    expect(render(base)).toContain('data-welcome="true"')
  })

  it('puts nothing between the greeting and the box it is laid out in', () => {
    expect(render({ ...base, draft: true })).toMatch(
      /data-welcome="true"><div class="[^"]*\bchat-welcome-heading\b/,
    )
  })

  it("never greets a sub-agent's session, even with no transcript loaded", () => {
    const spawned: Conversation = {
      ...base,
      id: 's_child',
      title: 'Film name: iii-pocket-teaser',
      parentId: 'console-parent',
    }
    expect(render(spawned)).not.toContain('data-welcome="true"')
    expect(
      render({
        ...base,
        spawnedBy: { kind: 'harness', name: 'Helper' } as never,
      }),
    ).not.toContain('data-welcome="true"')
  })

  it('never greets a session that has started', () => {
    expect(render({ ...base, started: true })).not.toContain(
      'data-welcome="true"',
    )
  })
})

describe('a chat that continues a session from its agent’s list', () => {
  const continued: Conversation = {
    ...base,
    id: 'c2',
    title: 'Fix the parser',
    harness: 'acp-opencode',
    sessionMetadata: {
      external_source: 'acp-opencode',
      external_session_id: 'ses_1',
      source_cwd: '/work/app',
    },
  }

  it('says the agent keeps the earlier messages, in place of the welcome', () => {
    const html = render(continued)
    expect(html).not.toContain('data-welcome="true"')
    // No catalogue in this render: the agent reads as its id (the app shows the catalogue's name).
    expect(html).toContain(
      'This chat continues “Fix the parser” in acp-opencode.',
    )
    expect(html).toContain(
      'acp-opencode remembers the earlier messages; they are not shown here.',
    )
  })

  it('says nothing once the chat has a message, or for an imported copy', () => {
    expect(
      render({
        ...continued,
        messages: [{ id: 'm1', role: 'user', content: 'Go on', createdAt: 2 }],
      }),
    ).not.toContain('data-continued-session')
    expect(
      render({
        ...continued,
        harness: 'acp-codex',
        sessionMetadata: {
          ...continued.sessionMetadata,
          external_source: 'codex',
        },
      }),
    ).not.toContain('data-continued-session')
  })

  describe('with a conversations context', () => {
    afterEach(() => {
      ctx.value = null
      setChatCapabilitiesForTests(null)
      setHarnessCatalogForTests(null)
    })
    const withHarness = (
      status: { present: boolean; stopped: boolean },
      extra: { modelOptions?: unknown[]; conversationLoadErrors?: object } = {},
    ) => {
      ctx.value = {
        conversations: [],
        connectionState: 'connected',
        modelOptions: [],
        catalogLoading: false,
        harnessStatus: {
          ...status,
          loading: false,
          installing: false,
          action: null,
          error: null,
          note: null,
        },
        getDraftText: () => undefined,
        getDraftAttachments: () => undefined,
        ...extra,
      }
    }
    const ready = () =>
      withHarness(
        { present: true, stopped: false },
        { modelOptions: [{ id: 'm', label: 'M' }] },
      )

    it('shows the line on a present, ready harness', () => {
      ready()
      expect(render(continued)).toContain('data-continued-session')
    })

    it('names the agent as the catalogue does', () => {
      ready()
      setChatCapabilitiesForTests({ harnesses: true })
      setHarnessCatalogForTests({
        default: 'iii',
        harnesses: [
          BUILT_IN_HARNESS,
          {
            id: 'acp-opencode',
            name: 'OpenCode',
            description: '',
            worker: 'acp-client',
            state: 'ready',
            capabilities: ALL_HARNESS_CAPABILITIES,
          },
        ],
      })
      expect(render(continued)).toContain(
        'This chat continues “Fix the parser” in OpenCode.',
      )
    })

    it('keeps the model setup screen when no model is connected', () => {
      withHarness({ present: true, stopped: false })
      const html = render(continued)
      expect(html).toContain('Set up a model')
      expect(html).not.toContain('data-continued-session')
    })

    it('says nothing when the transcript failed to load', () => {
      withHarness(
        { present: true, stopped: false },
        {
          modelOptions: [{ id: 'm', label: 'M' }],
          conversationLoadErrors: { c2: 'The transcript read timed out.' },
        },
      )
      expect(render(continued)).not.toContain('data-continued-session')
    })

    it('keeps the install screen when the harness is not there', () => {
      withHarness({ present: false, stopped: false })
      const html = render(continued)
      expect(html).toContain('Add harness')
      expect(html).not.toContain('data-continued-session')
    })

    it('keeps the start screen when the harness is stopped', () => {
      withHarness({ present: false, stopped: true })
      const html = render(continued)
      expect(html).toContain('Start harness')
      expect(html).not.toContain('data-continued-session')
    })
  })
})
