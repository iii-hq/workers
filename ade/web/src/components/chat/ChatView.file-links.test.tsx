// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'
import { ChatView } from './ChatView'

vi.mock('./background/ConversationBackground', () => ({
  ConversationBackground: () => null,
}))
vi.mock('@/lib/ide-setup', () => ({
  readIdeState: async () => 'absent',
  bringIde: async () => {},
  useIdeSetupNote: () => null,
}))
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

afterEach(() => {
  document.body.replaceChildren()
})

// Without the ide worker there are no folder controls, and a sub-agent's chat
// never has them: a click on a file offers the IDE in both.
it.each([false, true])(
  'offers the IDE for a clicked file (read-only chat: %s)',
  async (readOnly) => {
    const conversation: Conversation = {
      id: 's_1',
      title: 'Orchard',
      model: null,
      hydrated: true,
      messages: [
        {
          id: 'm1',
          role: 'assistant',
          content: 'See [the gate](/repo/gate.ts).',
          createdAt: 1,
        },
      ],
      createdAt: 1,
      updatedAt: 2,
      ...(readOnly ? { sessionMetadata: { read_only: true } } : {}),
    }
    const mutate = vi.fn()
    const container = document.body.appendChild(document.createElement('div'))
    const root = createRoot(container)
    await act(async () =>
      root.render(
        <TooltipProvider>
          <ChatView
            conversation={conversation}
            backend={{ id: 'real' } as ChatBackend}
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
      ),
    )
    const link = container.querySelector<HTMLButtonElement>(
      'button[title^="open /repo/gate.ts"]',
    )
    await act(async () => link?.click())
    expect(
      document.querySelector('[role="alertdialog"]')?.textContent,
    ).toContain('Add the IDE to open files?')
    await act(async () => root.unmount())
  },
)
