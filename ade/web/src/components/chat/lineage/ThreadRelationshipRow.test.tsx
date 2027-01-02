// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import { invalidateMentionViews, mentionDeleted } from '@/lib/mentions/views'
import {
  ThreadRelationshipRow,
  type ThreadRelationshipRowProps,
} from './ThreadRelationshipRow'
import type { ThreadShell } from './threadRelationships'

const mocks = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mocks.call }),
}))

const thread = (extra: Partial<ThreadShell> = {}): ThreadShell => ({
  id: 'a',
  title: 'Read the code',
  status: 'completed',
  createdAt: 1_000,
  updatedAt: null,
  startedAt: 1_000,
  completedAt: 15_000,
  lineage: { parentThreadId: 'main', relationshipToParent: 'subagent' },
  ...extra,
})

let root: Root
let host: HTMLElement
function draw(props: Partial<ThreadRelationshipRowProps> = {}) {
  act(() =>
    root.render(
      <TooltipProvider>
        <ThreadRelationshipRow
          threadId="a"
          kind="subagent"
          thread={thread()}
          status="completed"
          onOpen={vi.fn()}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
}
const button = () => host.querySelector('button') as HTMLButtonElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.call.mockReset()
  mocks.call.mockReturnValue(new Promise(() => {}))
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  document.body.innerHTML = ''
  publishLiveMentionViews('session', new Map())
  invalidateMentionViews()
  vi.unstubAllGlobals()
})

describe('the title of a row', () => {
  it('lays a right-to-left title out right to left', () => {
    const title = 'مراجعة صفحة الإعدادات'
    draw({ thread: thread({ title }) })
    const label = [...host.querySelectorAll('[dir="auto"]')].at(-1)
    expect(label?.textContent).toBe(title)
  })

  it('follows a rename, and says when the chat was deleted', () => {
    const hold = (chats: { id: string; title: string }[]) =>
      act(() => publishLiveMentionViews('session', chatMentionViews(chats)))
    hold([{ id: 'a', title: 'First name' }])
    // Not loaded: the list knows its id alone.
    draw({ kind: 'parent', thread: null, status: null })
    expect(button().textContent).toContain('First name')
    hold([{ id: 'a', title: 'Second name' }])
    expect(button().textContent).toContain('Second name')
    act(() => mentionDeleted('session', 'a'))
    hold([])
    expect(button().disabled).toBe(true)
    expect(button().getAttribute('aria-label')).toBe(
      'Second name, parent, deleted',
    )
    expect(button().lastElementChild?.textContent).toBe('Deleted')
    expect(host.querySelectorAll('button')).toHaveLength(1)
  })

  it('says so too while the engine still lists the deleted chat', () => {
    draw()
    expect(button().disabled).toBe(false)
    act(() => {
      publishLiveMentionViews(
        'session',
        chatMentionViews([{ id: 'a', title: 'Renamed since' }]),
      )
      mentionDeleted('session', 'a')
      publishLiveMentionViews('session', new Map())
    })
    expect(button().disabled).toBe(true)
    expect(button().lastElementChild?.textContent).toBe('Deleted')
    expect(button().textContent).toContain('Renamed since')
  })
})

describe('the end of a row', () => {
  const end = () => button().lastElementChild?.textContent

  it('says how long an agent took, and that one failed', () => {
    draw()
    expect(end()).toBe('14s')
    draw({ status: 'failed', thread: thread({ status: 'failed' }) })
    expect(end()).toBe('Failed')
    draw({ status: 'limited', thread: thread({ status: 'limited' }) })
    expect(end()).toBe('Limited')
    draw({ status: 'waiting', thread: thread({ status: 'waiting' }) })
    expect(end()).toBe('Waiting')
    draw({ status: 'pending', thread: thread({ startedAt: null }) })
    expect(end()).toBe('Queued')
    draw({ thread: thread({ startedAt: null, completedAt: null }) })
    expect(end()).toBe('Done')
  })

  it('says the state of a chat that is no agent', () => {
    draw({ kind: 'fork', status: 'idle' })
    expect(end()).toBe('Idle')
  })

  // iii's QA, 16 November 2026: green on a finished agent read as "active".
  it('marks a finished agent with a quiet dot, never a green one', () => {
    draw({ thread: thread(), status: 'completed' })
    const dot = host.querySelector('[data-status-dot="completed"]')
    expect(dot?.className).toContain('bg-ink-ghost')
    expect(host.querySelector('.bg-ok')).toBeNull()
  })

  it('shows the logo of the harness with the state on it', () => {
    draw({ status: 'running', harness: { id: 'iii', name: 'iii' } })
    expect(host.querySelector('[data-logo="iii"]')).not.toBeNull()
    expect(host.querySelector('[data-status-dot="running"]')).not.toBeNull()
  })
})

describe('the card of a chat', () => {
  const said = (text: string) => ({
    messages: [
      {
        entry_id: text,
        message: { role: 'assistant', content: [{ type: 'text', text }] },
      },
    ],
  })
  const conversation = {
    id: 'a',
    title: 'Read the code',
    model: 'openai::gpt-6.3-astra',
    thinkingLevel: 'high',
    speed: 'fast',
    messages: [],
    workingDir: '/work/other',
    createdAt: 1_000,
  }
  // Another state each time: what was read for one is kept.
  let at = 20_000
  const held = () => {
    at += 1
    return thread({
      updatedAt: at,
      conversation: { ...conversation, updatedAt: at },
    })
  }
  const reads = () =>
    mocks.call.mock.calls.filter(([fn]) => fn === 'session::messages-tail')
      .length
  const card = () => document.querySelector('[data-thread-hover-card]')
  const settle = (ms: number) =>
    act(async () => {
      await vi.advanceTimersByTimeAsync(ms)
    })
  const look = async () => {
    act(() => button().focus())
    await settle(1_000)
  }
  const leave = async () => {
    act(() => button().blur())
    await settle(1_000)
  }
  beforeEach(() => {
    vi.useFakeTimers()
    mocks.call.mockResolvedValue(said('## Done\n**All** fixed.'))
  })
  afterEach(() => vi.useRealTimers())

  it('reads nothing until somebody looks, then once', async () => {
    draw({
      thread: held(),
      harness: { id: 'iii', name: 'iii' },
      parentWorkingDir: '/work/main',
    })
    await settle(2_000)
    expect(reads()).toBe(0)
    // Keyboard focus opens the card as the pointer does.
    await look()
    const text = card()?.textContent ?? ''
    for (const fact of [
      'Read the code',
      'GPT-6.3 Astra · High',
      'Fast',
      'Done',
      '14s',
      'other',
      'Done All fixed.',
      'Click opens it beside this chat, Ctrl click in the main one.',
    ])
      expect(text).toContain(fact)
    await leave()
    expect(card()).toBeNull()
    await look()
    expect(reads()).toBe(1)
  })

  it.each([
    ['an agent at work', 'running', () => held()],
    ['a chat without a time', 'completed', () => thread()],
  ])('reads the last words of %s at each look', async (_name, status, make) => {
    draw({ status, thread: make() })
    await look()
    await leave()
    mocks.call.mockResolvedValue(said('Something new.'))
    await look()
    expect(card()?.textContent).toContain('Something new.')
  })

  it('names the branch where the folder is a worktree', async () => {
    mocks.call.mockImplementation((fn: string) =>
      Promise.resolve(
        fn === 'worktree::validate'
          ? { valid: true, managed: true, worktree_id: 'w1' }
          : fn === 'worktree::get'
            ? {
                worktree_id: 'w1',
                repo_path: '/work/main',
                path: '/work/other',
                branch: 'fix/login',
                lifecycle: 'active',
              }
            : said('Fixed.'),
      ),
    )
    draw({ thread: held(), parentWorkingDir: '/work/main' })
    await look()
    expect(card()?.textContent).toContain('Branchfix/login')
  })

  it('says when the last message cannot be read, and tries again', async () => {
    mocks.call.mockRejectedValueOnce(new Error('offline'))
    draw({ thread: held() })
    await look()
    expect(card()?.textContent).toContain('could not be read')
    await leave()
    await look()
    expect(card()?.textContent).toContain('All fixed.')
  })

  it('has the same facts in its menu, for a screen nobody hovers on', async () => {
    draw({ thread: held() })
    const press = async (el?: Element | null) => {
      act(() => (el as HTMLElement | null)?.click())
      await settle(500)
    }
    await press(host.querySelector('[aria-label="Actions for Read the code"]'))
    await press(
      [...document.querySelectorAll('[role="menuitem"]')].find(
        (el) => el.textContent === 'Details',
      ),
    )
    const dialog = document.querySelector('[role="dialog"]')
    expect(dialog?.textContent).toContain('GPT-6.3 Astra · High')
    expect(dialog?.textContent).toContain('All fixed.')
  })
})

describe('stopping from a row', () => {
  const stop = () =>
    host.querySelector<HTMLButtonElement>('[aria-label="Stop Read the code"]')

  it('has its button, which waits while the stop is on its way', () => {
    draw({ status: 'running' })
    expect(stop()).toBeNull()
    draw({ status: 'running', onStop: vi.fn() })
    expect(stop()?.disabled).toBe(false)
    // Under a finger it is in the menu alone.
    expect(stop()?.className).toContain('pointer-coarse:hidden')
    draw({ status: 'running', onStop: vi.fn(), stopping: true })
    expect(stop()?.disabled).toBe(true)
  })
})
