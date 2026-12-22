// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AttentionItem, StartedWork } from './types'

vi.mock('@iii-dev/console-ui', () => {
  const none = () => null
  const button = ({ acts: _, variant: _v, size: _s, label, ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { acts?: boolean; variant?: string; size?: string; label?: string }) => <button aria-label={label} {...p} />
  const plain = ({ children }: { children?: ReactNode }) => <span>{children}</span>
  return { Badge: plain, Button: button, IconButton: button, Input: none, StatusPanel: none, Markdown: none, Skeleton: none, Switch: none, DropdownMenuItem: button, useConfirm: () => ({ confirm: async () => true, dialog: null }) }
})
vi.mock('@iii-dev/console-ui/format', () => ({ errorCode: () => 'failed', errorMessage: String }))
vi.mock('./messages', () => ({ MessageRow: () => null }))
vi.mock('./queue', () => ({ isNavigation: () => false }))
vi.mock('./schedules', () => ({ useMinute: () => 1_000_000 }))
import { startedAsks } from './first'
import type { NeedsHandlers } from './needsyou'
import { JustStarted } from './started-view'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const work: StartedWork = { activity_id: 'a', external_id: 's', name: 'Read the README of this project', kind: 'agent.session', project_id: 'p', observed_state: 'waiting', reason: null, started_at: 900_000, finished_at: null, line: null, cost_usd: null }
const approval = {
  id: 'i', activity_id: 'a', project_id: 'p', source: 'harness', kind: 'approval', severity: 'warning', title: 'Call coder::read-file', description: null, state: 'open', created_at: 900_000, activity_kind: 'agent.session', activity_label: 'Agent session', waits: true,
  call: { function_id: 'coder::read-file', words: 'Read README.md', arguments: '{"path":"README.md"}', asked_by: 'Read the README of this project' },
  actions: [{ id: 'approve', label: 'Approve' }, { id: 'deny', label: 'Deny' }],
} as unknown as AttentionItem

let root: Root
let box: HTMLElement
let sent: { fn: string; input: unknown }[]
let settle: (value: unknown) => void
let chats: string[]
const handlers = {
  host: { iii: { call: (fn: string, input: unknown) => (sent.push({ fn, input }), new Promise((resolve) => (settle = resolve))), addConnectionStateListener: () => () => undefined } } as unknown as Host,
  projectName: () => 'Project X',
  onChanged: () => undefined,
  onOpenChat: (a: { id: string }) => chats.push(a.id),
} as unknown as NeedsHandlers
const show = (items: AttentionItem[], phone = false) =>
  act(async () => root.render(<JustStarted started={{ items: [work], leave: () => undefined, refresh: () => undefined }} asks={startedAsks([work], items, [])} handlers={handlers} selectedId={null} onOpenChat={() => undefined} phone={phone} />))
const button = (name: string) => [...box.querySelectorAll('button')].find((b) => (b.textContent || b.getAttribute('aria-label')) === name)

beforeEach(() => {
  sent = []
  chats = []
  box = document.createElement('div')
  root = createRoot(box)
})
afterEach(() => act(() => root.unmount()))

describe('what just started and waits', () => {
  it('leads to the whole call when its words leave something out, on a phone too', async () => {
    for (const phone of [false, true]) {
      await show([approval], phone)
      expect(button('See all of it')).toBeUndefined()
      await show([{ ...approval, call: { function_id: 'shell::fs::rm', words: 'Delete dist and 14 more', arguments: null, asked_by: null, cut: true } }], phone)
      expect(button('Approve')).toBeDefined()
      await act(async () => button('See all of it')?.click())
    }
    expect(chats).toEqual(['a', 'a'])
    expect(sent).toEqual([])
  })
  it('says what it wants, and takes the answer in its own row', async () => {
    await show([approval])
    expect(box.textContent).toContain('Read the README of this project wants to read README.md')
    expect(box.textContent).not.toContain('Waits for you')
    await act(async () => button('Approve')?.click())
    expect(sent.map((s) => s.fn)).toEqual(['control-plane::attention::respond'])
    // The machine closes the item before it answers: the row stays to say how it went.
    await show([])
    expect(box.textContent).toContain('wants to read README.md')
    await act(async () => settle({ status: 'completed' }))
    expect(box.textContent).toContain('can call it now')
  })
  it('has both answers on a phone', async () => {
    await show([approval], true)
    expect([button('Approve'), button('Deny')].every(Boolean)).toBe(true)
  })
})
