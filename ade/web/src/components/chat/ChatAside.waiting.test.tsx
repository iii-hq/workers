// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { useChatsWithObserverWaiting } from '@/hooks/use-observer-waiting'
import { listWaitingSessions } from '@/lib/backend/observers'
import { rowActivity } from '@/lib/chat-row-activity'
import { resetFoldedGroups } from '@/lib/context-groups'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import type { Conversation } from '@/types/chat'
import { ChatAside } from './ChatAside'

const mocks = vi.hoisted(() => ({ ctx: {} as Record<string, unknown> }))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => mocks.ctx,
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async () => ({}),
    addConnectionStateListener: () => () => {},
  }),
}))
vi.mock('./ChatView', () => ({ ChatView: () => null }))

function chat(id: string, link: Partial<Conversation> = {}): Conversation {
  return {
    id,
    title: id,
    status: 'done',
    messages: [],
    model: null,
    createdAt: 1,
    updatedAt: 2,
    ...link,
  }
}

it('shares one observer read across the sidebar and the real Related chats list', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  resetFoldedGroups()
  const main = chat('main')
  const chats = [
    main,
    chat('side', { sessionMetadata: { side_chat_of: 'main' } }),
    chat('fork', { forkedFrom: 'main' }),
    chat('helper', { parentId: 'main' }),
    chat('other', { parentId: 'main', status: 'working' }),
  ]
  publishLiveMentionViews('session', chatMentionViews(chats))
  const sessions = ['side', 'fork', 'helper'].map((session_id) => ({
    session_id,
    observers: 1,
    labels: ['child'],
  }))
  const call = vi
    .fn()
    .mockResolvedValueOnce({ sessions })
    .mockResolvedValue({ sessions: [] })
  const off = vi.fn()
  const onAnyObserversChanged = vi.fn((_refresh: () => void) => off)
  const backend = {
    id: 'real',
    listWaitingSessions: () => listWaitingSessions({ call }),
    onAnyObserversChanged,
  }
  mocks.ctx = {
    backend,
    conversations: chats,
    connectionState: 'connected',
    modelOptions: [],
    watchConversation: () => () => {},
    getDraftText: () => undefined,
    shellAvailable: false,
    githubAvailable: false,
  }
  function SidebarStatus({ visible }: { visible: boolean }) {
    const listed = useChatsWithObserverWaiting(chats, backend, visible)
    return visible ? <output>{rowActivity(listed[2])}</output> : null
  }
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  const row = (id: string) =>
    host.querySelector(`[data-lineage-row="${id}"] button`)?.textContent
  const render = (sidebar: boolean) =>
    act(async () =>
      root.render(
        <TooltipProvider>
          <SidebarStatus visible={sidebar} />
          <ChatAside
            conversation={main}
            side="right"
            phone={false}
            sheetOpen={false}
            onSheetOpenChange={vi.fn()}
            request={null}
            observers={[]}
            onDisposeObserver={vi.fn()}
            pendingQuote={null}
            onPendingQuoteChange={vi.fn()}
            onJumpToMessage={vi.fn()}
            engineSideChats
          />
        </TooltipProvider>,
      ),
    )
  try {
    await render(true)
    expect(call).toHaveBeenCalledOnce()
    expect(call).toHaveBeenCalledWith('harness::observers::waiting', {})
    expect(onAnyObserversChanged).toHaveBeenCalledOnce()
    expect(host.querySelector('output')?.textContent).toBe('observer')
    for (const id of ['side', 'fork', 'helper'])
      expect(row(id)).toContain('Waiting')
    expect(host.textContent).toContain('2 helpers: 1 at work, 1 waiting')
    const header = () =>
      host.querySelector(
        'section[aria-label="Related chats"] button[aria-expanded]',
      )?.textContent
    expect(header()).toContain('1 waiting')
    expect(header()).not.toContain('1 done')
    expect(chats.every((c) => !c.waitingOn)).toBe(true)

    await act(async () => onAnyObserversChanged.mock.calls[0][0]())
    expect(call).toHaveBeenCalledTimes(2)
    expect(host.querySelector('output')?.textContent).not.toBe('observer')
    expect(header()).toContain('1 done')
    expect(header()).not.toContain('1 waiting')
    expect(row('side')).toContain('Done')
    expect(row('fork')).toContain('Done')
    expect(host.textContent).toContain('2 helpers: 1 at work, 1 done')

    // A pinned pane or a phone can show Related chats alone.
    await render(false)
    expect(off).not.toHaveBeenCalled()
    call.mockResolvedValueOnce({ sessions })
    await act(async () => onAnyObserversChanged.mock.calls[0][0]())
    expect(call).toHaveBeenCalledTimes(3)
    expect(row('side')).toContain('Waiting')
    expect(header()).toContain('1 waiting')
  } finally {
    act(() => root.unmount())
    publishLiveMentionViews('session', new Map())
    host.remove()
    vi.unstubAllGlobals()
  }
  expect(off).toHaveBeenCalledOnce()
})
