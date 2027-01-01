// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { PhoneBar } from '@/components/workspace/PhoneBar'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import { loadPhoneChatView, savePhoneChatView } from '@/lib/phone-chat-view'
import { useHoldPhoneBar, usePhoneBack } from '@/lib/phone-shell'

const chats = vi.hoisted(() => ({ rows: [] as unknown[] }))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({ conversations: chats.rows }),
}))
vi.mock('@/components/workspace/use-screen-options', async (original) => {
  const { MessageSquareText, Traces } = await import('@iii-workers/icons')
  return {
    ...(await original<object>()),
    useScreenOptions: () => ({
      screenOptions: [
        { value: 'chat', label: 'chat', icon: MessageSquareText },
        { value: 'traces', label: 'Traces', icon: Traces },
      ],
      extPageTitles: new Map(),
    }),
  }
})

let host: HTMLElement
let root: Root

beforeEach(() => {
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  chats.rows = []
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  window.sessionStorage.clear()
})

const workspace = {
  activeTab: { id: 't1', screens: ['chat', 'traces'] },
  activatePaneTab: vi.fn(),
} as unknown as UseWorkspaceTabsReturn

function bar(props: Partial<Parameters<typeof PhoneBar>[0]> = {}) {
  return (
    <PhoneBar
      workspace={workspace}
      home={false}
      panelIndex={0}
      onHome={() => {}}
      onOpen={() => {}}
      {...props}
    />
  )
}

const labels = () =>
  [...host.querySelectorAll('button')].map((b) => b.textContent)

describe('PhoneBar', () => {
  it('lists Home and the open workspace’s pages, the one on show marked', async () => {
    await act(async () => root.render(bar()))
    expect(labels()).toEqual(['Home', 'Chat', 'Traces'])
    expect(host.querySelector('[aria-current="page"]')?.textContent).toBe(
      'Chat',
    )
  })

  it('opens the page a button names', async () => {
    const onOpen = vi.fn()
    await act(async () => root.render(bar({ onOpen })))
    await act(async () => host.querySelectorAll('button')[2].click())
    expect(onOpen).toHaveBeenCalledWith(1)
  })

  it('says that a chat needs the person', async () => {
    chats.rows = [{ id: 'c1', status: 'done', statusReason: 'awaiting answer' }]
    await act(async () => root.render(bar()))
    expect(
      host.querySelector('[aria-label="Chat, a chat needs you"]'),
    ).not.toBeNull()
  })

  it('leaves while a screen one level in holds it, and never over Home', async () => {
    function Held({ held }: { held: boolean }) {
      useHoldPhoneBar(held)
      return null
    }
    const draw = (held: boolean, home = false) => (
      <>
        <Held held={held} />
        {bar({ home })}
      </>
    )
    await act(async () => root.render(draw(true)))
    expect(host.querySelector('nav')).toBeNull()
    await act(async () => root.render(draw(true, true)))
    expect(host.querySelector('nav')).not.toBeNull()
    await act(async () => root.render(draw(false)))
    expect(host.querySelector('nav')).not.toBeNull()
  })
})

describe('usePhoneBack', () => {
  function Screen({ active, onBack }: { active: boolean; onBack: () => void }) {
    usePhoneBack(active, onBack)
    return null
  }

  it('turns the phone’s back into the page’s own', async () => {
    const onBack = vi.fn()
    await act(async () => root.render(<Screen active onBack={onBack} />))
    await act(async () => {
      window.history.back()
      await new Promise((resolve) =>
        window.addEventListener('popstate', resolve, { once: true }),
      )
    })
    expect(onBack).toHaveBeenCalledTimes(1)
  })

  it('takes its history entry away when the page is left by its button', async () => {
    const onBack = vi.fn()
    const back = vi.spyOn(window.history, 'back')
    await act(async () => root.render(<Screen active onBack={onBack} />))
    await act(async () =>
      root.render(<Screen active={false} onBack={onBack} />),
    )
    expect(back).toHaveBeenCalledTimes(1)
    expect(onBack).not.toHaveBeenCalled()
    back.mockRestore()
  })
})

describe('the chat’s phone view', () => {
  it('starts on the list and comes back to the chat after a reload', () => {
    expect(loadPhoneChatView('p1')).toBe('list')
    savePhoneChatView('p1', 'chat')
    expect(loadPhoneChatView('p1')).toBe('chat')
    expect(loadPhoneChatView('p2')).toBe('list')
  })
})
