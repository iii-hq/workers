// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import { setMentionSessionOpener } from '@/lib/mentions/open-session'
import { iiiMentionRuntime, setMentionRuntime } from '@/lib/mentions/runtime'
import type { MentionProvider, MentionView } from '@/lib/mentions/types'
import {
  getMentionViewState,
  mentionDeleted,
  mentionRenamed,
  primeMentionView,
  refreshMentionViews,
  requestMentionView,
} from '@/lib/mentions/views'
import { WorkerMentionPill } from '../mentions/WorkerMentionPill'
import { ChatName } from './ChatName'

const provider: MentionProvider = {
  v: 1,
  name: 'session',
  label: 'Sessions',
  icon: 'session',
  search: 'session::mention::search',
  getFunctionId: 'session::mention::get',
}

let stored: Record<string, string>
const get = vi.fn(
  async (
    _provider: MentionProvider,
    id: string,
  ): Promise<MentionView | null> =>
    id in stored ? { id, label: stored[id], open: { session: id } } : null,
)
const opened = vi.fn()
let container: HTMLDivElement
let root: Root
let offOpener: () => void

function hold(chats: { id: string; title: string; draft?: boolean }[]) {
  return act(async () =>
    publishLiveMentionViews('session', chatMentionViews(chats)),
  )
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  stored = { s_1: 'Fix login bug' }
  setMentionRuntime({
    listProviders: async () => [provider],
    search: async () => [],
    get,
  })
  offOpener = setMentionSessionOpener(opened)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  offOpener()
  publishLiveMentionViews('session', new Map())
  setMentionRuntime(iiiMentionRuntime)
  vi.unstubAllGlobals()
})

async function settle() {
  for (let i = 0; i < 4; i++) {
    await act(async () => {
      await new Promise<void>((resolve) => setTimeout(resolve, 0))
    })
  }
}

async function render(node: React.ReactNode) {
  await act(async () => root.render(node))
  await settle()
}

const button = () => container.querySelector('button')

describe('ChatName', () => {
  it('shows a held chat under its live title, without a read', async () => {
    await hold([{ id: 's_1', title: 'Fix login bug' }])
    await render(<ChatName sessionId="s_1" fallbackTitle="old" />)
    expect(button()?.textContent).toBe('Fix login bug')
    await hold([{ id: 's_1', title: 'Fix the login loop' }])
    expect(button()?.textContent).toBe('Fix the login loop')
    expect(button()?.getAttribute('aria-label')).toBe(
      'Open chat Fix the login loop',
    )
    expect(get).not.toHaveBeenCalled()
  })

  it('reads a chat this tab does not hold once, however many name it', async () => {
    await render(
      <>
        <ChatName sessionId="s_1" />
        <ChatName sessionId="s_1" />
        <ChatName sessionId="s_1" fallbackTitle="old" />
      </>,
    )
    expect(
      [...container.querySelectorAll('button')].map((b) => b.textContent),
    ).toEqual(['Fix login bug', 'Fix login bug', 'Fix login bug'])
    expect(get).toHaveBeenCalledTimes(1)
  })

  it('opens the chat, and only that: the row around it does not toggle', async () => {
    const row = vi.fn()
    await hold([{ id: 's_1', title: 'Fix login bug' }])
    await render(
      // biome-ignore lint/a11y/useKeyWithClickEvents lint/a11y/noStaticElementInteractions: stands in for a row
      <div onClick={row}>
        <ChatName sessionId="s_1" />
      </div>,
    )
    act(() => button()?.click())
    expect(opened).toHaveBeenCalledExactlyOnceWith('s_1')
    expect(row).not.toHaveBeenCalled()
  })

  it('names a deleted chat by its last title, and has nothing to click', async () => {
    await render(
      <>
        <ChatName sessionId="gone" fallbackTitle="Old plan" />
        <ChatName sessionId="gone" />
      </>,
    )
    expect(button()).toBeNull()
    expect(
      [...container.querySelectorAll('[data-chat-gone]')].map(
        (n) => n.textContent,
      ),
    ).toEqual(['Old plan (deleted)', 'Deleted chat'])
    const [named, unnamed] = container.querySelectorAll('[data-chat-gone]')
    expect(named.classList).toContain('line-through')
    expect(unnamed.classList).not.toContain('line-through')
  })

  it('stops being a link when the chat it shows is deleted', async () => {
    await hold([{ id: 's_1', title: 'Fix login bug' }])
    await render(<ChatName sessionId="s_1" fallbackTitle="Fix login" />)
    expect(button()).not.toBeNull()
    delete stored.s_1
    // What `session::on-deleted` does.
    mentionDeleted('session', 's_1')
    await hold([])
    await settle()
    expect(button()).toBeNull()
    // The name it had last, not the one written down earlier.
    expect(container.textContent).toBe('Fix login bug (deleted)')
  })

  /** The next read answers only when told to. */
  function heldRead() {
    let answer: (view: MentionView | null) => void = () => {}
    get.mockImplementationOnce(
      () => new Promise<MentionView | null>((resolve) => (answer = resolve)),
    )
    return (view: MentionView | null) => act(async () => answer(view))
  }

  it('stays deleted when a read from before the delete answers late', async () => {
    const answer = heldRead()
    await render(<ChatName sessionId="s_1" fallbackTitle="Fix login" />)
    await act(async () => mentionDeleted('session', 's_1'))
    expect(button()).toBeNull()
    await answer({ id: 's_1', label: 'Fix login bug' })
    await settle()
    expect(button()).toBeNull()
    expect(get).toHaveBeenCalledTimes(1)
  })

  it('keeps a deleted chat and its last title while it is read again', async () => {
    await render(<ChatName sessionId="s_1" />)
    delete stored.s_1
    await act(async () => mentionDeleted('session', 's_1'))
    const answer = heldRead()
    await act(async () => {
      void requestMentionView('session', 's_1', { force: true })
    })
    expect(button()).toBeNull()
    await answer(null)
    expect(container.textContent).toBe('Fix login bug (deleted)')
  })

  it('reads once more when a rename overtakes the read', async () => {
    const answer = heldRead()
    await render(<ChatName sessionId="s_1" />)
    stored.s_1 = 'Fix the login loop'
    await act(async () => {
      mentionRenamed('session', 's_1', 'Fix the login loop', Date.now())
      mentionRenamed('session', 's_1', 'Fix the login loop', Date.now())
    })
    expect(get).toHaveBeenCalledTimes(1)
    await answer({ id: 's_1', label: 'Fix login bug' })
    await settle()
    expect(button()?.textContent).toBe('Fix the login loop')
    expect(get).toHaveBeenCalledTimes(2)
  })

  it('takes a new name even when the read for it fails', async () => {
    await render(<ChatName sessionId="s_1" />)
    get.mockRejectedValueOnce(new Error('worker restarting'))
    await act(async () =>
      mentionRenamed('session', 's_1', 'Second name', Date.now()),
    )
    await settle()
    expect(button()?.textContent).toBe('Second name')

    // And when the rename comes while a read that fails is on its way.
    let fail: (error: Error) => void = () => {}
    get.mockImplementationOnce(
      () => new Promise<MentionView | null>((_, reject) => (fail = reject)),
    )
    await act(async () => {
      void requestMentionView('session', 's_1', { force: true })
    })
    await act(async () =>
      mentionRenamed('session', 's_1', 'Third name', Date.now()),
    )
    await act(async () => fail(new Error('worker restarting')))
    expect(button()?.textContent).toBe('Third name')
  })

  it('keeps a new name when an old answer comes and the next read fails', async () => {
    const answer = heldRead()
    await render(<ChatName sessionId="s_1" />)
    await act(async () =>
      mentionRenamed('session', 's_1', 'New name', Date.now()),
    )
    get.mockRejectedValueOnce(new Error('worker restarting'))
    await answer({ id: 's_1', label: 'Fix login bug' })
    await settle()
    expect(get).toHaveBeenCalledTimes(2)
    expect(button()?.textContent).toBe('New name')
  })

  it('keeps what it read when that is newer than a rename that came late', async () => {
    const answer = heldRead()
    await render(<ChatName sessionId="s_1" />)
    await act(async () => mentionRenamed('session', 's_1', 'Second', 2_000))
    get.mockRejectedValueOnce(new Error('worker restarting'))
    const updated_at = new Date(3_000).toISOString()
    await answer({ id: 's_1', label: 'Third', updated_at })
    await settle()
    expect(button()?.textContent).toBe('Third')
    expect(get).toHaveBeenCalledTimes(1)
  })

  it('has the new name when a chat is renamed before its first read, which fails', async () => {
    let fail: (error: Error) => void = () => {}
    get.mockImplementationOnce(
      () => new Promise<MentionView | null>((_, reject) => (fail = reject)),
    )
    await render(<ChatName sessionId="s_1" />)
    await act(async () =>
      mentionRenamed('session', 's_1', 'New name', Date.now()),
    )
    expect(button()?.textContent).toBe('New name')
    await act(async () => fail(new Error('worker restarting')))
    expect(button()?.textContent).toBe('New name')
  })

  it('shows a new name at once, also while a read is on its way', async () => {
    await render(<ChatName sessionId="s_1" />)
    const answer = heldRead()
    await act(async () => {
      void requestMentionView('session', 's_1', { force: true })
    })
    await act(async () =>
      mentionRenamed('session', 's_1', 'New name', Date.now()),
    )
    expect(button()?.textContent).toBe('New name')
    await answer({ id: 's_1', label: 'New name' })
    await settle()
    expect(get).toHaveBeenCalledTimes(2)
  })

  it('reads its chat again after a break, and shows the old name until then', async () => {
    await render(
      <>
        <ChatName sessionId="s_1" />
        <ChatName sessionId="s_1" />
      </>,
    )
    // Renamed while nobody here could hear of it.
    const answer = heldRead()
    await act(async () => refreshMentionViews())
    expect(button()?.textContent).toBe('Fix login bug')
    await answer({ id: 's_1', label: 'Fix the login loop' })
    expect(button()?.textContent).toBe('Fix the login loop')
    expect(get).toHaveBeenCalledTimes(2)
  })

  it('does not wait for a read the break cut off', async () => {
    const answer = heldRead()
    await render(<ChatName sessionId="s_1" />)
    stored.s_1 = 'Fix the login loop'
    await act(async () => refreshMentionViews())
    await settle()
    expect(button()?.textContent).toBe('Fix the login loop')
    await answer({ id: 's_1', label: 'Fix login bug' })
    expect(button()?.textContent).toBe('Fix the login loop')
  })

  it('takes no late answer from before the break, shown or pushed out', async () => {
    for (const others of [0, 501]) {
      const answer = heldRead()
      const read = requestMentionView('session', 's_1', { force: true })
      await settle()
      await act(async () => {
        refreshMentionViews()
        for (let i = 0; i < others; i++)
          primeMentionView('session', { id: `more-${i}`, label: 'Other' })
      })
      await answer({ id: 's_1', label: 'Before the break' })
      await read
      expect(getMentionViewState('session', 's_1')).not.toMatchObject({
        view: { label: 'Before the break' },
      })
    }
  })

  it('stays deleted when a late answer finds its entry pushed out', async () => {
    const answer = heldRead()
    await render(<ChatName sessionId="s_1" />)
    await act(async () => {
      mentionDeleted('session', 's_1')
      for (let i = 0; i < 501; i++)
        primeMentionView('session', { id: `other-${i}`, label: 'Other' })
    })
    await answer({ id: 's_1', label: 'Fix login bug' })
    expect(getMentionViewState('session', 's_1').status).not.toBe('ready')
  })

  it('keeps a click in its card from the row around it', async () => {
    const row = vi.fn()
    await render(
      // biome-ignore lint/a11y/useKeyWithClickEvents lint/a11y/noStaticElementInteractions: stands in for a row
      <div onClick={row}>
        <ChatName sessionId="s_1" />
      </div>,
    )
    await act(async () => button()?.focus())
    await settle()
    const card = document.querySelector('[data-slot="tooltip-content"]')
    expect(card).not.toBeNull()
    act(() => (card as HTMLElement).click())
    expect(row).not.toHaveBeenCalled()
  })

  it('lets the shortcuts through, and keeps the keys that press it', async () => {
    const heard: string[] = []
    const listen = (event: KeyboardEvent) => heard.push(event.key)
    window.addEventListener('keydown', listen)
    await render(<ChatName sessionId="s_1" />)
    for (const key of ['k', 'Enter', ' '])
      button()?.dispatchEvent(
        new KeyboardEvent('keydown', { key, bubbles: true }),
      )
    window.removeEventListener('keydown', listen)
    expect(heard).toEqual(['k'])
  })

  it('keeps a link when the read fails: the chat may well be there', async () => {
    get.mockRejectedValueOnce(new Error('worker restarting'))
    await render(<ChatName sessionId="s_1" />)
    expect(button()?.textContent).toBe('Chat')
  })

  it('has words for an empty title and for one that is only the id', async () => {
    await hold([
      { id: 's_1', title: '  ' },
      { id: 's_2', title: 's_2' },
    ])
    await render(
      <>
        <ChatName sessionId="s_1" />
        <ChatName sessionId="s_2" />
      </>,
    )
    expect(container.textContent).toBe('Untitled sessionUntitled session')
  })
})

describe('the @session pill', () => {
  it('follows a rename of a chat the tab holds', async () => {
    await render(<WorkerMentionPill name="session" id="s_1" openOnClick />)
    expect(container.textContent).toBe('Fix login bug')
    await hold([{ id: 's_1', title: 'Fix the login loop' }])
    expect(container.textContent).toBe('Fix the login loop')
  })

  it('follows a rename of a chat it does not hold', async () => {
    await render(<WorkerMentionPill name="session" id="s_1" openOnClick />)
    await act(async () =>
      mentionRenamed('session', 's_1', 'Fix login bug', Date.now()),
    )
    expect(get).toHaveBeenCalledTimes(1)
    stored.s_1 = 'Fix the login loop'
    await act(async () =>
      mentionRenamed('session', 's_1', 'Fix the login loop', Date.now()),
    )
    await settle()
    expect(container.textContent).toBe('Fix the login loop')
  })

  it('reads as deleted once its chat is', async () => {
    await hold([{ id: 's_1', title: 'Fix login bug' }])
    await render(<WorkerMentionPill name="session" id="s_1" openOnClick />)
    delete stored.s_1
    // What `session::on-deleted` does.
    mentionDeleted('session', 's_1')
    await hold([])
    await settle()
    expect(
      container.querySelector('[data-mention-state="missing"]')?.textContent,
    ).toBe('Fix login bug')
    expect(button()).toBeNull()
  })
})

describe('a rename and a delete', () => {
  it('reads nothing for a chat no name shows', () => {
    mentionRenamed('session', 's_9', 'Anything', Date.now())
    mentionDeleted('session', 's_9')
    expect(get).not.toHaveBeenCalled()
  })
})
