import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'
import type { ComposerSubmitPayload } from './Composer'

const composer = vi.hoisted(() => ({
  props: null as null | {
    submitBlocked?: boolean
    onSubmit: (payload: ComposerSubmitPayload) => Promise<void>
  },
}))
vi.mock('./Composer', () => ({
  Composer: (props: NonNullable<typeof composer.props>) => {
    composer.props = props
    return <textarea />
  },
}))

import { ChatView } from './ChatView'

const stream = vi.fn(async function* () {})
const side: Conversation = {
  id: 's_side',
  title: 'Side chat',
  model: null,
  hydrated: true,
  messages: [],
  createdAt: 20,
  updatedAt: 30,
  sessionMetadata: { side_chat_of: 'main' },
}
const props = (gate: React.ReactNode, agreed: string | null) => ({
  since: 20,
  empty: null,
  locked: { label: 'GPT-6 Luna', model: 'openai::gpt-6-luna', agreed },
  gate,
})
function render(gate: React.ReactNode, agreed: string | null) {
  const mutate = vi.fn()
  return renderToStaticMarkup(
    <TooltipProvider>
      <ChatView
        conversation={side}
        backend={{ id: 'mock', stream } as unknown as ChatBackend}
        modelOptions={[]}
        catalogLoading={false}
        onUpdateModel={mutate}
        onUpdateThinkingLevel={mutate}
        onUpdateWorkingDir={mutate}
        onAppendMessage={mutate}
        onPatchMessage={mutate}
        onCompactConversation={mutate}
        side={props(gate, agreed)}
      />
    </TooltipProvider>,
  )
}
const send = () =>
  composer.props?.onSubmit({ text: 'Why five?', attachments: [] })

afterEach(() => {
  composer.props = null
  stream.mockClear()
})

describe('ChatView while a side chat has something to settle', () => {
  // Prevents: a conversation read by a company the person never agreed to.
  it('shows the question and sends nothing, whoever asks for it', async () => {
    const html = render(<p>Let OpenAI read this conversation?</p>, null)
    expect(html).toContain('Let OpenAI read this conversation?')
    expect(composer.props?.submitBlocked).toBe(true)
    await send()
    expect(stream).not.toHaveBeenCalled()
  })

  it('names the provider in the send once it is settled', async () => {
    render(null, 'openai')
    expect(composer.props?.submitBlocked).toBe(false)
    await send()
    expect(stream).toHaveBeenCalledTimes(1)
    expect(stream.mock.calls[0]).toEqual([
      expect.stringContaining('Why five?'),
      'openai::gpt-6-luna',
      expect.objectContaining({
        sideChatLocked: true,
        sideChatAgreed: 'openai',
      }),
    ])
  })
})
