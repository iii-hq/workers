// @vitest-environment jsdom
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import { ChatView } from './ChatView'

vi.mock('./background/ConversationBackground', () => ({
  ConversationBackground: () => null,
}))

const text = (text: string) => ({ type: 'text' as const, text })

/**
 * Workers find what a chat shows by these marks: `[data-chat-session-id]` in
 * `ade/skills/injectable-ui.md`. The voice worker lights up the word it says
 * with them (`voice/ui/src/read/shown.ts`), and nothing there would fail.
 */
it('draws the marks that workers find a reply by', () => {
  const noop = vi.fn()
  document.body.innerHTML = renderToStaticMarkup(
    <TooltipProvider>
      <ChatView
        conversation={{
          id: 's_garden',
          title: 'The garden',
          model: null,
          hydrated: true,
          messages: transcriptToMessages([
            {
              entry_id: 'e_1',
              message: {
                role: 'user',
                content: [text('How is the garden?')],
                timestamp: 1,
              },
            },
            {
              entry_id: 'e_2',
              message: {
                role: 'assistant',
                content: [
                  text('It grows, see [the plan](docs/plan.md).'),
                  text('Water it:\n\n```sh\nwater --all\n```'),
                ],
                stop_reason: 'end',
                model: 'm',
                provider: 'p',
                timestamp: 2,
              },
            },
          ]),
          createdAt: 1,
          updatedAt: 2,
        }}
        backend={{ id: 'mock' } as ChatBackend}
        modelOptions={[]}
        catalogLoading={false}
        onUpdateModel={noop}
        onUpdateThinkingLevel={noop}
        onUpdateWorkingDir={noop}
        onAppendMessage={noop}
        onPatchMessage={noop}
        onCompactConversation={noop}
      />
    </TooltipProvider>,
  )
  const chat = document.querySelector('[data-chat-session-id="s_garden"]')
  const reply = (id: string) =>
    [
      ...(chat?.querySelectorAll('[data-message-list] [data-message-row]') ??
        []),
    ]
      .find((row) =>
        row.getAttribute('data-message-row')?.split(' ').includes(id),
      )
      ?.querySelector('[data-message-role="assistant"] .chat-prose')

  expect(reply('e_2:0')?.textContent).toContain('It grows, see the plan.')
  expect(reply('e_2:0')?.querySelector('.chat-prose-link')?.textContent).toBe(
    'the plan',
  )
  expect(
    reply('e_2:1')?.querySelector('[data-code-block]')?.textContent,
  ).toContain('water --all')
  expect(chat?.querySelector('[data-message-role="user"]')).not.toBeNull()
})
