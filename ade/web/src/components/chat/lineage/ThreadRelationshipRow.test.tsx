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
        chatMentionViews([{ id: 'a', title: 'Read the code' }]),
      )
      mentionDeleted('session', 'a')
      publishLiveMentionViews('session', new Map())
    })
    expect(button().disabled).toBe(true)
    expect(button().lastElementChild?.textContent).toBe('Deleted')
    expect(button().textContent).toContain('Read the code')
  })
})

describe('the end of a row', () => {
  const end = () => button().lastElementChild?.textContent

  it('says the state of an agent', () => {
    draw()
    expect(end()).toBe('Done')
    draw({ status: 'failed' })
    expect(end()).toBe('Failed')
  })

  it('says the state of a chat that is no agent', () => {
    draw({ kind: 'fork', status: 'idle' })
    expect(end()).toBe('Idle')
  })

  it('shows the logo of the harness with the state on it', () => {
    draw({ status: 'running', harness: { id: 'iii', name: 'iii' } })
    expect(host.querySelector('[data-logo="iii"]')).not.toBeNull()
    expect(host.querySelector('[data-status-dot="running"]')).not.toBeNull()
  })
})
