import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { buildTurnMetadata } from '@/lib/backend/real'
import { sideChatQuote } from '@/lib/chat-aside'
import type { Conversation } from '@/types/chat'
import { ChatView } from './ChatView'
import type { ComposerSubmitPayload } from './composer/host'
import { DEFAULT_SYSTEM_PROMPT_STATE } from './system-prompt-selection'

const statusCall = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: statusCall }),
}))
// No conversations provider unless a test installs one.
const ctx = vi.hoisted(() => ({ value: null as unknown }))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ctx.value,
}))
const composer = vi.hoisted(() => ({
  mounts: 0,
  props: null as null | {
    model: string | null
    submitBlocked: boolean
    onModelChange: (model: string) => Promise<boolean>
    onSubmit: (payload: ComposerSubmitPayload) => Promise<void>
  },
}))
vi.mock('./Composer', () => ({
  Composer: (props: NonNullable<typeof composer.props>) => {
    composer.props = props
    composer.mounts += 1
    return <textarea />
  },
}))
const stream = vi.fn(async function* () {})
const updateModel = vi.fn()
const previewModelSwitch = vi.fn()
const session: Conversation = {
  id: 'new-native-copy',
  title: 'Imported',
  model: null,
  hydrated: true,
  started: true,
  messages: [
    {
      id: 'original-assistant',
      role: 'assistant',
      content: 'Original answer',
      model: 'external-model',
      createdAt: 1,
    },
  ],
  createdAt: 1,
  updatedAt: 2,
  sessionMetadata: {
    external_source: 'codex',
    external_session_id: 'source',
    source_cwd: '/source/project',
  },
}
function render(
  conversation: Conversation,
  side?: React.ComponentProps<typeof ChatView>['side'],
) {
  const noop = vi.fn()
  renderToStaticMarkup(
    <TooltipProvider>
      <ChatView
        conversation={conversation}
        backend={
          { id: 'mock', stream, previewModelSwitch } as unknown as ChatBackend
        }
        modelOptions={[{ id: 'ade::chosen', label: 'Chosen ADE model' }]}
        catalogLoading={false}
        onUpdateModel={updateModel}
        onUpdateThinkingLevel={noop}
        onUpdateWorkingDir={noop}
        onAppendMessage={noop}
        onPatchMessage={noop}
        onCompactConversation={noop}
        side={side}
      />
    </TooltipProvider>,
  )
  if (!composer.props) throw new Error('Native composer did not mount')
  return composer.props
}
beforeEach(() => {
  ctx.value = null
  composer.mounts = 0
  statusCall.mockReset().mockResolvedValue(null)
  stream.mockClear()
  updateModel.mockReset()
  previewModelSwitch.mockReset().mockResolvedValue({
    needsCompaction: false,
    tokens: 100,
    usable: 10000,
  })
  composer.props = null
})
it.each([null, '/ade/project'])(
  'applies the first selected model while imported setup is incomplete (directory: %s)',
  async (workingDir) => {
    const props = render({ ...session, workingDir })
    expect(props.submitBlocked).toBe(true)
    await expect(props.onModelChange('ade::chosen')).resolves.toBe(true)
    expect(previewModelSwitch).toHaveBeenCalledWith(
      session.id,
      'ade::chosen',
      undefined,
    )
    expect(updateModel).toHaveBeenCalledWith(session.id, 'ade::chosen')
    expect(stream).not.toHaveBeenCalled()
  },
)
it('does not apply an imported model selection when the context preview fails', async () => {
  previewModelSwitch.mockRejectedValueOnce(new Error('Context unavailable'))
  const props = render({ ...session, workingDir: '/ade/project' })
  await expect(props.onModelChange('ade::chosen')).resolves.toBe(false)
  expect(previewModelSwitch).toHaveBeenCalledOnce()
  expect(updateModel).not.toHaveBeenCalled()
})
it('does not adopt the source model or project and blocks ordinary sends and compaction until configured', async () => {
  for (const conversation of [
    session,
    { ...session, model: 'ade::chosen' },
    { ...session, workingDir: '/ade/project' },
  ]) {
    const props = render(conversation)
    expect(props.submitBlocked).toBe(true)
    if (!conversation.model) expect(props.model).toBeNull()
    await props.onSubmit({ text: 'Continue', attachments: [] })
    await props.onSubmit({ text: '/compact', attachments: [] })
  }
  expect(stream).not.toHaveBeenCalled()
})
it('continues through the normal backend with the chosen ADE model and project', async () => {
  const props = render({
    ...session,
    model: 'ade::chosen',
    workingDir: '/ade/project',
  })
  expect(props.submitBlocked).toBe(false)
  await props.onSubmit({ text: 'Continue', attachments: [] })
  expect(stream).toHaveBeenCalledTimes(1)
  expect(stream.mock.calls[0]).toEqual([
    'Continue',
    'ade::chosen',
    expect.objectContaining({
      sessionId: 'new-native-copy',
      workingDir: '/ade/project',
    }),
  ])
  expect(
    buildTurnMetadata('new-native-copy', 'message', '/ade/project'),
  ).toMatchObject({ fs_scope: { root: '/ade/project' } })
})

it('sends selected prompt and skills on the first native turn despite imported assistant text', async () => {
  const props = render({
    ...session,
    model: 'ade::chosen',
    workingDir: '/ade/project',
    systemPrompt: {
      ...DEFAULT_SYSTEM_PROMPT_STATE,
      choice: 'custom',
      customText: 'ADE instructions',
      strategy: 'override',
    },
    skills: ['ade-skill'],
  })
  await props.onSubmit({ text: 'Continue', attachments: [] })
  expect(statusCall).toHaveBeenCalledWith('harness::status', {
    session_id: 'new-native-copy',
    verbose: true,
  })
  expect(stream).toHaveBeenCalledWith(
    'Continue',
    'ade::chosen',
    expect.objectContaining({
      systemPrompt: { body: 'ADE instructions', strategy: 'override' },
      skills: ['ade-skill'],
    }),
  )
})
it('sends an explicitly selected agent only when no native turn exists', async () => {
  const configured = {
    ...session,
    model: 'ade::chosen',
    workingDir: '/ade/project',
    agentProfile: { id: 'ade-agent', name: 'ADE agent' },
  }
  await render(configured).onSubmit({ text: 'Continue', attachments: [] })
  expect(stream).toHaveBeenCalledWith(
    'Continue',
    'ade::chosen',
    expect.objectContaining({
      agent: 'ade-agent',
      systemPrompt: null,
      skills: undefined,
    }),
  )
  stream.mockClear()
  statusCall.mockResolvedValue({ turn_id: 'native-turn' })
  await render(configured).onSubmit({ text: 'Continue', attachments: [] })
  expect(stream).toHaveBeenCalledWith(
    'Continue',
    'ade::chosen',
    expect.not.objectContaining({ agent: 'ade-agent' }),
  )
})
it('inherits established native turn configuration after reopening without requiring a new project selection', async () => {
  statusCall.mockResolvedValue({ turn_id: 'native-turn' })
  const props = render({
    ...session,
    model: 'ade::chosen',
    workingDir: null,
    systemPrompt: {
      ...DEFAULT_SYSTEM_PROMPT_STATE,
      choice: 'custom',
      customText: 'Old selection',
    },
    skills: ['old-skill'],
  })
  await props.onSubmit({ text: 'Continue', attachments: [] })
  expect(stream).toHaveBeenCalledWith(
    'Continue',
    'ade::chosen',
    expect.objectContaining({
      workingDir: null,
      systemPrompt: null,
      skills: undefined,
    }),
  )
})

it('checks turn state again on every send when a previous native turn disappears', async () => {
  const props = render({ ...session, model: 'ade::chosen', workingDir: null })
  statusCall.mockResolvedValueOnce({ turn_id: 'native-turn' })
  await props.onSubmit({ text: 'Continue', attachments: [] })
  expect(stream).toHaveBeenCalledTimes(1)
  await props.onSubmit({ text: 'Continue after reset', attachments: [] })
  expect(statusCall).toHaveBeenCalledTimes(2)
  expect(stream).toHaveBeenCalledTimes(1)
})
it('allows only one first submission while its native turn lookup is pending', async () => {
  let resolveStatus!: (status: null) => void
  statusCall.mockReturnValueOnce(
    new Promise((resolve) => {
      resolveStatus = resolve
    }),
  )
  const props = render({
    ...session,
    model: 'ade::chosen',
    workingDir: '/ade/project',
  })
  const first = props.onSubmit({ text: 'First', attachments: [] })
  const second = props.onSubmit({ text: 'Duplicate', attachments: [] })
  await second
  expect(statusCall).toHaveBeenCalledTimes(1)
  expect(stream).not.toHaveBeenCalled()
  resolveStatus(null)
  await first
  expect(stream).toHaveBeenCalledTimes(1)
  expect(stream).toHaveBeenCalledWith('First', 'ade::chosen', expect.anything())
  await props.onSubmit({ text: 'Next', attachments: [] })
  expect(stream).toHaveBeenCalledTimes(2)
})

function installDrafts() {
  const setDraftText = vi.fn()
  const setDraftAttachments = vi.fn()
  ctx.value = {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    shellAvailable: false,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
    hasConversation: () => true,
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    setDraftText,
    setDraftAttachments,
  }
  return { setDraftText, setDraftAttachments }
}

it('puts a send the imported-session check turns away back into the draft', async () => {
  const { setDraftText, setDraftAttachments } = installDrafts()
  const props = render({
    ...session,
    model: 'ade::chosen',
    workingDir: '/ade/project',
  })
  const attachment = {
    id: 'a1',
    name: 'notes.txt',
    type: 'text/plain',
    size: 3,
  }
  // The composer has already cleared itself when the lookup fails.
  statusCall.mockRejectedValueOnce({
    code: 'invocation_failed',
    message: 'state is down',
  })
  await props.onSubmit({ text: 'Keep me', attachments: [attachment] as never })
  expect(stream).not.toHaveBeenCalled()
  expect(setDraftText).toHaveBeenCalledWith('new-native-copy', 'Keep me')
  expect(setDraftAttachments).toHaveBeenCalledWith('new-native-copy', [
    attachment,
  ])
})

describe('a side chat quote', () => {
  const quote = { messageId: 'source', text: 'The views stay local.' }
  const configured = {
    ...session,
    model: 'ade::chosen',
    workingDir: '/ade/project',
  }

  it('goes out ahead of the question and is reported sent', async () => {
    const onQuoteSent = vi.fn()
    const props = render(configured, {
      since: 0,
      empty: null,
      quote,
      onQuoteSent,
    })
    await props.onSubmit({ text: 'Do they sync?', attachments: [] })
    expect(stream).toHaveBeenCalledWith(
      `${sideChatQuote(quote.text)}Do they sync?`,
      'ade::chosen',
      expect.anything(),
    )
    expect(onQuoteSent).toHaveBeenCalledWith(quote)
  })

  it('is reported sent when the message goes out, not when the reply ends', async () => {
    let finish: () => void = () => {}
    stream.mockImplementationOnce(async function* () {
      await new Promise<void>((resolve) => {
        finish = resolve
      })
    })
    const onQuoteSent = vi.fn()
    const props = render(configured, {
      since: 0,
      empty: null,
      quote,
      onQuoteSent,
    })
    const sending = props.onSubmit({ text: 'Do they sync?', attachments: [] })
    await vi.waitFor(() => expect(stream).toHaveBeenCalled())
    expect(onQuoteSent).toHaveBeenCalledWith(quote)
    finish()
    await sending
    expect(onQuoteSent).toHaveBeenCalledTimes(1)
  })

  it('stays in its chip when the send is turned away', async () => {
    const { setDraftText } = installDrafts()
    const onQuoteSent = vi.fn()
    const props = render(configured, {
      since: 0,
      empty: null,
      quote,
      onQuoteSent,
    })
    statusCall.mockRejectedValueOnce({
      code: 'invocation_failed',
      message: 'state is down',
    })
    await props.onSubmit({ text: 'Do they sync?', attachments: [] })
    expect(stream).not.toHaveBeenCalled()
    expect(onQuoteSent).not.toHaveBeenCalled()
    expect(setDraftText).toHaveBeenCalledWith(
      'new-native-copy',
      'Do they sync?',
    )
  })
})
