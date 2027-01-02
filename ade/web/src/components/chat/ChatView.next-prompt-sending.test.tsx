// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { ComposerSubmitPayload } from './composer/host'

const mocks = vi.hoisted(() => ({
  offered: vi.fn(),
  submit: undefined as undefined | ((payload: unknown) => unknown),
  mode: Promise.resolve(),
}))
vi.mock('@/hooks/use-next-prompt', () => ({
  useNextPrompt: (_chat: unknown, offered: boolean) => {
    mocks.offered(offered)
  },
}))
vi.mock('@/hooks/use-chat-settings', async (original) => ({
  ...(await original<object>()),
  useChatSettings: () => ({ settings: { next_prompt: { enabled: true } } }),
}))
vi.mock('@/hooks/use-approval-settings', async (original) => {
  const real = await original<typeof import('@/hooks/use-approval-settings')>()
  const settled = () => mocks.mode
  return {
    ...real,
    useApprovalSettings: (id: string, enabled?: boolean) => ({
      ...real.useApprovalSettings(id, enabled),
      settled,
    }),
  }
})
vi.mock('./Composer', () => ({
  Composer: (props: { onSubmit: typeof mocks.submit }) => {
    mocks.submit = props.onSubmit
    return <textarea />
  },
}))

import { isNextPromptDismissed } from '@/lib/next-prompt'
import { ChatView } from './ChatView'

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.offered.mockClear()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

// Prevents: the suggestion just sent stands in the empty box again until the
// message is in the transcript, and a second Enter sends it once more.
it('offers none while a message is on its way', async () => {
  let arrive = () => {}
  mocks.mode = new Promise<void>((resolve) => {
    arrive = resolve
  })
  const stream = vi.fn(async function* () {
    yield* []
  })
  const mutate = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={{
            id: 's_chat',
            title: 'Fix the build',
            model: 'openai::one',
            hydrated: true,
            status: 'done',
            messages: [
              { id: 'm1', role: 'user', content: 'Fix it', createdAt: 1 },
              { id: 'm2', role: 'assistant', content: 'Fixed.', createdAt: 2 },
            ],
            createdAt: 1,
            updatedAt: 2,
          }}
          backend={{ id: 'mock', stream } as unknown as ChatBackend}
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
  expect(mocks.offered).toHaveBeenLastCalledWith(true)
  const message: ComposerSubmitPayload = { text: 'Commit it', attachments: [] }
  await act(async () => void mocks.submit?.(message))
  expect(stream).not.toHaveBeenCalled()
  expect(mocks.offered).toHaveBeenLastCalledWith(false)
  // Nor in a view that is opened meanwhile.
  expect(isNextPromptDismissed('m2')).toBe(true)
  await act(async () => arrive())
  await vi.waitFor(() => expect(stream).toHaveBeenCalledOnce())
})
