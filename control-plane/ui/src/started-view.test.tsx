// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AttentionItem, StartedWork } from './types'

const confirm = vi.hoisted(() => vi.fn(async (_: unknown) => true))
vi.mock('@iii-dev/console-ui', () => {
  const none = () => null
  const button = ({ acts: _, variant: _v, size: _s, label, ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { acts?: boolean; variant?: string; size?: string; label?: string }) => <button aria-label={label} {...p} />
  const plain = ({ children }: { children?: ReactNode }) => <span>{children}</span>
  return { Badge: plain, Button: button, IconButton: button, Input: none, StatusPanel: none, Markdown: none, Skeleton: none, Switch: none, DropdownMenuItem: button, useConfirm: () => ({ confirm, dialog: null }) }
})
vi.mock('@iii-dev/console-ui/format', () => ({ errorCode: () => 'failed', errorMessage: String }))
vi.mock('./messages', () => ({ MessageRow: () => null }))
vi.mock('./queue', () => ({ isNavigation: () => false }))
vi.mock('./schedules', () => ({ useMinute: () => 1_000_000 }))
import { startedAsks } from './first'
import type { QueueEntry } from './model'
import { type NeedsHandlers, NeedsYouRow } from './needsyou'
import { FinalAnswer, JustStarted } from './started-view'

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

describe('a sending of a fix that waits', () => {
  const title = 'Send Fix #10 to GitHub and open its pull request'
  const undo = 'It makes a branch and a pull request, which can be closed. Nothing goes live.'
  const push = {
    ...approval, subject: { type: 'function_id', value: 'iii-cloud::handoff::push' },
    call: { function_id: 'iii-cloud::handoff::push', words: title, arguments: null, asked_by: 'Fix #10 · production', cut: true },
    asked: { sends: { undo, repository: 'ada/loja-api', branch: 'iii-cloud/ready-production', message: 'Add the comma\n\nSame cause.',
      changes: [{ what: 'Adds the comma', files: [{ file: 'brindes.py' }], tested: 'said', with: 'pytest' }, { files: [{ file: 'extra.py' }] }], more_files: 2 } },
  } as unknown as AttentionItem

  it('says what changes and what can be taken back, and opens where it goes in its row', async () => {
    for (const phone of [false, true]) {
      await act(async () => root.render(<NeedsYouRow key={String(phone)} entry={{ item: push, activity: null, tone: 'wait', pin: 1 } as unknown as QueueEntry} handlers={handlers} narrow={phone} now={1_000_000} step={null} onActing={() => undefined} />))
      expect(box.textContent).toContain('send Fix #10 to GitHub and open its pull request')
      expect([...box.querySelectorAll('li')].map((li) => li.textContent)).toEqual(['Adds the comma · brindes.py · Tested with pytest, the agent says', 'Also changes, with no word of the agent · extra.py', '2 more files'])
      expect(box.textContent).toContain(undo)
      expect(box.textContent).not.toContain('iii-cloud/ready-production')
      expect(button('See all of it')).toBeUndefined()
      await act(async () => button('Details')?.click())
      expect([...box.querySelectorAll('dd')].map((dd) => dd.textContent)).toEqual(['ada/loja-api', 'iii-cloud/ready-production', 'Add the comma\n\nSame cause.'])
      expect(sent).toEqual([])
      await act(async () => button('Show less')?.click())
      expect(box.querySelectorAll('dd')).toHaveLength(0)
    }
  })
})

it('what "Do it for me" has ready opens its review on the cloud\'s page (D-197)', async () => {
  const context = { at: 'deploy', env: 'e1' }
  const ready = {
    ...approval, id: 'control-plane:fix:1', source: 'control-plane', kind: 'action_required', title: 'Ready to deploy · Explain the swaps', call: null,
    description: 'Checked on this machine. Its review says what changes in production before anything goes live.', subject: { type: 'fix', value: '{}' }, name: 'Publish commits · production',
    actions: [{ id: 'review', label: 'Review and deploy', style: 'primary', open: { page_id: 'iii-cloud', context } }, { id: 'dismiss', label: 'Dismiss' }],
  } as unknown as AttentionItem
  const opened: AttentionItem[] = []
  const to = { ...handlers, onOpenPane: ({ item }: { item: AttentionItem }) => opened.push(item) } as unknown as NeedsHandlers
  await act(async () => root.render(<NeedsYouRow entry={{ item: ready, activity: null, tone: 'wait', pin: 1 } as unknown as QueueEntry} handlers={to} narrow={false} now={1_000_000} step={null} onActing={() => undefined} />))
  expect(box.textContent).toContain('Explain the swaps')
  await act(async () => button('Review and deploy')?.click())
  expect([opened, sent]).toEqual([[ready], []])
})

describe("an agent's command that waits", () => {
  const names = Array.from({ length: 8 }, (_, i) => `Work ${i + 1}`)
  const stop = {
    ...approval, id: 'control-plane:approval:c', source: 'control-plane', title: 'An agent wants to stop 8 activities', description: `stop ${names.slice(0, 5).join(', ')}`, subject: { type: 'command', value: 'stop' },
    call: { function_id: null, words: 'Stop “Work 1” and 7 more', arguments: null, asked_by: null, cut: true },
  } as unknown as AttentionItem
  const row = (phone: boolean) => act(async () => root.render(<NeedsYouRow entry={{ item: stop, activity: null, tone: 'wait', pin: 1 } as unknown as QueueEntry} handlers={handlers} narrow={phone} now={1_000_000} step={null} onActing={() => undefined} />))

  it('opens all it would touch in its own row, by name and project, and approves nothing', async () => {
    for (const phone of [false, true]) {
      await row(phone)
      expect(box.textContent).toContain('An agent')
      expect(box.textContent).not.toContain('Work 8')
      await act(async () => button('See all of it')?.click())
      expect(sent.splice(0)).toEqual([{ fn: 'control-plane::attention::get', input: { item_id: 'control-plane:approval:c' } }])
      await act(async () => settle({ ...stop, call: { ...stop.call, will_apply: names.map((name) => ({ activity_id: name, name, kind: 'agent.session', project_id: 'p' })) } }))
      expect([...box.querySelectorAll('li')].map((li) => li.textContent)).toEqual(names.map((n) => `${n}Project X`))
      await act(async () => button('Show less')?.click())
      expect(box.querySelectorAll('li')).toHaveLength(0)
    }
    expect(chats).toEqual([])
  })
  it('says that it changed since it was asked when the machine has no list, never an empty one', async () => {
    await row(false)
    await act(async () => button('See all of it')?.click())
    await act(async () => settle(stop))
    expect(box.textContent).toContain("changed since the agent asked, so approving it won't run")
  })
  it('says why the list did not come, and asks again', async () => {
    await row(false)
    await act(async () => button('See all of it')?.click())
    await act(async () => settle(Promise.reject(new Error('no answer'))))
    expect(box.textContent).toContain("The list didn't load. Error: no answer")
    await act(async () => button('Try again')?.click())
    expect(sent).toHaveLength(2)
  })
})

it("an answer that asks for the deploy says that it was done since, and in which one (D-220)", async () => {
  const result = { text: 'You need to merge it and deploy it on the page.', at: 1_000, took_ms: null, cost_usd: null, input_tokens: null, output_tokens: null }
  const show = (at?: number) => act(async () => root.render(<FinalAnswer result={result} by={null} deployedAs={at ? { number: 18, at } : undefined} />))
  await show(2_000)
  expect(box.textContent).toContain('After this answer, it went in deployment #18.')
  // The conversation went on after the deploy, or nothing was deployed.
  for (const at of [500, undefined]) {
    await show(at)
    expect(box.textContent).not.toContain('deployment')
  }
})

describe('what goes live', () => {
  // D-94: the chat that checked them is of a fix that is live already, and there is nothing to fix.
  it('commits of the person are deployed by their name', async () => {
    const own = {
      ...approval, id: 'control-plane:fix:1', source: 'control-plane', kind: 'action_required', title: 'Ready to deploy · Ignore .venv/', description: 'Checked on this machine. Deploy it to put your commits live in production.', call: null,
      actions: [{ id: 'deploy', label: 'Deploy', style: 'primary' }, { id: 'dismiss', label: 'Dismiss' }],
    } as unknown as AttentionItem
    const chat = { id: 'a', kind: 'agent.session', name: 'Fix #5 · production', project_id: 'p', observed_state: 'idle' } as never
    for (const phone of [false, true]) {
      await act(async () => root.render(<NeedsYouRow entry={{ item: own, activity: chat, tone: 'wait', pin: 1 } as unknown as QueueEntry} handlers={handlers} narrow={phone} now={1_000_000} step={null} onActing={() => undefined} />))
      expect(box.querySelector('b')?.textContent).toBe('Ignore .venv/')
      expect(box.querySelector('.cp-wk-what')?.textContent).toBe('Ready to deploy')
      expect(box.textContent).not.toContain('Fix #5')
      expect(button('Deploy')).toBeDefined()
    }
  })
})

describe('somebody else asks to receive (D-81)', () => {
  const asks = {
    ...approval, id: 'control-plane:channel-request:r1', activity_id: null, project_id: null, source: 'control-plane', kind: 'action_required', title: 'Bob (@bob) wants to receive what needs you on Telegram.', description: 'Until you accept, nothing changes: it keeps going where it goes now.',
    subject: { type: 'channel', value: 'Telegram' }, call: null, activity_kind: null, activity_label: null, actions: [{ id: 'accept', label: 'Accept' }, { id: 'refuse', label: 'Refuse' }],
  } as unknown as AttentionItem
  const channels = [{ channel: 'telegram', label: 'Telegram', found: true, enabled: true, kinds: [], sends_to: { label: 'Ana (@ana)' }, change_requests: [{ id: 'r1', who: 'Bob (@bob)', sender_id: '7421003', asked_at: 1, by: 'request', state: 'waiting' }] }]

  it('says who, on which channel, who receives now and what they could do, with both answers at hand, on a phone too', async () => {
    for (const phone of [false, true]) {
      await act(async () => root.render(<NeedsYouRow key={String(phone)} entry={{ item: asks, activity: null, tone: 'wait', pin: 1 } as unknown as QueueEntry} handlers={{ ...handlers, channels }} narrow={phone} now={1_000_000} step={null} onActing={() => undefined} />))
      expect(box.querySelector('b')?.textContent).toBe('Bob (@bob)')
      expect(box.querySelector('.cp-wk-what')?.textContent).toBe('wants to receive what needs you on Telegram.')
      expect(box.textContent).toContain('Telegram sends to Ana (@ana) until you accept. Whoever receives can also approve what your agents ask for.')
      // Accepting says who goes and who comes first; what the person does not confirm is not sent.
      confirm.mockResolvedValueOnce(false)
      await act(async () => button('Accept')?.click())
      expect(sent.splice(0)).toEqual([{ fn: 'control-plane::channels::list', input: {} }])
      await act(async () => settle({ channels }))
      expect(confirm.mock.lastCall?.[0]).toMatchObject({ title: 'Send to Bob (@bob) instead of Ana (@ana)?' })
      expect(sent).toEqual([])
      expect(button('Accept')?.disabled).toBe(false)
      await act(async () => button('Accept')?.click())
      await act(async () => settle({ channels }))
      expect(sent.splice(0).at(-1)).toEqual({ fn: 'control-plane::attention::respond', input: { item_id: asks.id, action_id: 'accept' } })
      await act(async () => settle({ status: 'failed', message: 'Try again.' }))
      expect(box.textContent).toContain('Try again.')
      expect(box.textContent).toContain('Telegram sends to Ana (@ana) until you accept.')
      await act(async () => button('Refuse')?.click())
      expect(sent.splice(0)).toEqual([{ fn: 'control-plane::attention::respond', input: { item_id: asks.id, action_id: 'refuse' } }])
      await act(async () => settle({ status: 'completed' }))
      expect(box.querySelector('.cp-wk-what')?.textContent).toBe("doesn't receive it")
      expect(box.textContent).toContain('Refused')
    }
  })
})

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
