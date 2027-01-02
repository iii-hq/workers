// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { setupFixture } from '../../tests/mine.fixture'
import { browserSettings } from './browser-settings'
import { type MineListing, MineView } from './MineView'

vi.mock('@iii-dev/console-ui', () => ({
  Button: 'button',
  Skeleton: 'span',
  List: 'div',
  ListItem: ({ children, onClick }: { children: ReactNode; onClick: () => void }) => (
    <button type="button" onClick={onClick}>
      {children}
    </button>
  ),
  Eyebrow: ({ children }: { children: ReactNode }) => <h2>{children}</h2>,
  EmptyState: ({ title }: { title: string }) => <div>{title}</div>,
  StatusPanel: ({ headline, action }: { headline: string; action?: ReactNode }) => (
    <div>
      {headline}
      {action}
    </div>
  ),
}))

const empty: MineListing = { items: [], unread: [] }
const call = vi.fn(async (_fn: string, _payload: Record<string, unknown>): Promise<MineListing> => empty)
const open = vi.fn()
const onOpenEntry = vi.fn()
const host = { iii: { call }, panels: { open } } as unknown as Host
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('localStorage', { getItem: () => null })
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(() => {
  act(() => root.unmount())
  document.body.replaceChildren()
  window.history.replaceState(null, '', '/')
  vi.unstubAllGlobals()
  vi.clearAllMocks()
})

const start = () => act(async () => root.render(<MineView host={host} nav={null} onOpenEntry={onOpenEntry} />))
const headings = () => [...document.querySelectorAll('h2')].map((heading) => heading.textContent)
const click = (label: string) =>
  act(async () => {
    const target = [...document.querySelectorAll('button')].find((button) => button.textContent?.includes(label))
    expect(target).toBeDefined()
    target!.click()
  })

it('groups and counts the list in reading order, with just the name for a secret', async () => {
  call.mockResolvedValueOnce(setupFixture)
  await start()
  expect(call).toHaveBeenCalledWith('directory::mine::list', {})
  expect(headings()).toEqual([
    'Instructions (1)',
    'Learned from your chats (1)',
    'Memories (214)',
    'Skills (1)',
    'Agents (1)',
    'Settings (1)',
    'Secrets (1)',
  ])
  expect(document.body.textContent).toContain('214 memories about you and how you work')
  expect(document.body.textContent).toContain('personal')
  expect(document.body.textContent).toContain('Only the names. The values stay in the vault.')
  expect(document.body.textContent).toContain('DEMO_KEY')
  const setting = document.querySelector('[aria-label="Settings"] button')
  expect(setting?.textContent).toMatch(/^Model of a new chat.*harness\.chat\.default_model\.model$/)
})

it('opens the existing editors, memory bank and worker setting', async () => {
  call.mockResolvedValueOnce(setupFixture)
  await start()
  await click('reviewer')
  expect(onOpenEntry).toHaveBeenCalledWith('agents', 'reviewer')
  await click('review-release')
  expect(onOpenEntry).toHaveBeenCalledWith('skills', 'review-release-notes-before-sending-them-to-the-team')
  await click('214 memories')
  expect(open).toHaveBeenCalledWith({ pageId: 'memory', context: { type: 'memory', bank: 'personal' } })
  await click('Keep it short')
  expect(open).toHaveBeenCalledWith({ pageId: 'memory', context: { type: 'bank', bank: 'personal' } })
  await click('Model of a new chat')
  expect(window.location.hash).toBe('#/configuration/workers/default-harness/chat/default_model/model')
})

it('uses the singular for one memory and leaves out empty groups', async () => {
  call.mockResolvedValueOnce({ items: [{ kind: 'memories', worker: 'memory', name: 'mine', count: 1 }], unread: [] })
  await start()
  expect(headings()).toEqual(['Memories (1)'])
  expect(document.body.textContent).toContain('1 memory about you and how you work')
})

it.each([
  { code: 'function_not_found' },
  Error('Function directory::mine::list not found'),
])('recognizes a worker without the list function (%o)', async (error) => {
  call.mockRejectedValueOnce(error)
  await start()
  expect(document.body.textContent).toContain('This needs a newer iii-directory.')
  expect(document.body.textContent).not.toContain('Try again')
})

it('keeps partial results, names a failed worker once and asks again', async () => {
  call.mockResolvedValueOnce({
    items: [{ kind: 'agent', name: 'reviewer', worker: 'iii-directory' }],
    unread: [
      { worker: 'memory', reason: 'failed' },
      { worker: 'memory', reason: 'failed' },
      { worker: 'secrets', reason: 'not_installed' },
      { worker: 'computer', reason: 'not_installed' },
    ],
  })
  await start()
  expect(document.body.textContent).toContain('reviewer')
  expect(document.body.textContent).toContain("memory didn't answer, so what it keeps isn't on this list.")
  expect(document.body.textContent).toContain("secrets isn't installed.")
  expect(document.body.textContent).not.toContain("computer isn't installed.")
  expect(document.body.textContent?.match(/Try again/g)).toHaveLength(1)
  await click('Try again')
  expect(call).toHaveBeenCalledTimes(2)
  expect(call).toHaveBeenLastCalledWith('directory::mine::list', {})
  expect(document.body.textContent).not.toContain("didn't answer")
})

it('shows loading, retries a failed call and distinguishes an empty list', async () => {
  let reject!: (error: Error) => void
  call.mockReturnValueOnce(
    new Promise<MineListing>((_, fail) => {
      reject = fail
    }),
  )
  await start()
  expect(document.querySelector('[aria-label="Loading your setup"]')).toBeTruthy()
  await act(async () => reject(Error('timeout')))
  expect(document.body.textContent).toContain('Couldn’t load your setup.')
  await click('Try again')
  expect(document.body.textContent).toContain('Nothing saved yet')
})

it('lists only what was changed, an empty string too, and shows no values', async () => {
  const getItem = vi.fn((key: string) => {
    if (key === 'iii-theme') return ''
    if (key === 'iii-chat-pinned-models') return 'private-model'
    return null
  })
  vi.stubGlobal('localStorage', { getItem })
  await start()
  expect(new Set(getItem.mock.calls.map(([key]) => key))).toEqual(new Set(browserSettings.map(({ key }) => key)))
  expect(document.body.textContent).toContain('Theme')
  expect(document.body.textContent).toContain('Pinned models')
  expect(document.body.textContent).not.toContain('Chat list layout')
  expect(headings()).toEqual(['Settings of this browser (2)'])
  expect(document.body.textContent).not.toContain('Nothing saved yet')
  expect(document.body.innerHTML).not.toContain('private-model')
  expect(document.body.innerHTML).not.toContain('iii-chat-pinned-models')
})

it('keeps the list readable when browser storage throws', async () => {
  vi.stubGlobal('localStorage', {
    getItem() {
      throw new Error('denied')
    },
  })
  call.mockResolvedValueOnce(setupFixture)
  await start()
  expect(document.body.textContent).toContain('reviewer')
  expect(document.body.textContent).not.toContain('denied')
})
