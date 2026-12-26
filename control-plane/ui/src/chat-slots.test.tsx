// @vitest-environment jsdom
import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => {
  const button = ({ acts: _, variant: _v, size: _s, ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { acts?: boolean; variant?: string; size?: string }) => <button {...p} />
  const plain = ({ children }: { children?: ReactNode }) => <span>{children}</span>
  const none = () => null
  return { Badge: plain, Button: button, Chip: plain, DropdownMenu: plain, DropdownMenuTrigger: plain, IconButton: button, Input: none, Kbd: plain, StatusPanel: none, Skeleton: none, Switch: none, DropdownMenuItem: button, DropdownMenuContent: plain, DropdownMenuSeparator: none, DropdownMenuLabel: plain, useConfirm: () => ({ confirm: async () => true, dialog: null }) }
})
vi.mock('@iii-dev/console-ui/format', () => ({ errorCode: () => 'failed', errorMessage: String, unwrapEnvelope: (v: unknown) => v }))
import { createCardRenderer } from './chat-slots'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const item = {
  id: 'i', activity_id: 'a', project_id: 'p', source: 'harness', kind: 'approval', severity: 'warning', title: 'Call shell::fs::rm', description: null, state: 'open', created_at: 1,
  call: { function_id: 'shell::fs::rm', words: 'Delete dist and 14 more', arguments: null, asked_by: 'Clean up', cut: true },
  actions: [{ id: 'approve', label: 'Approve' }, { id: 'deny', label: 'Deny' }],
}

it('a card of the chat leads to the whole call, in the conversation of who asks', async () => {
  const opened: string[] = []
  const called: string[] = []
  const iii = { call: async (fn: string) => (called.push(fn), fn === 'control-plane::activities::get' ? { activity: { external_id: 's' } } : {}), addConnectionStateListener: () => () => undefined }
  const host = { iii, chat: { openConversation: (id: string) => opened.push(id) } } as unknown as Host
  const box = document.createElement('div')
  const root = createRoot(box)
  const message = { functionId: 'control-plane::attention::list', input: {}, output: { items: [item] } } as unknown as FunctionCallMessage
  await act(async () => root.render(createCardRenderer(host).tryRender(message)))
  expect(box.textContent).toContain('Clean up')
  await act(async () => [...box.querySelectorAll('button')].find((b) => b.textContent === 'See all of it')?.click())
  expect(opened).toEqual(['s'])
  expect(called).not.toContain('control-plane::attention::respond')
  act(() => root.unmount())
})

it('says by name what a stop from the chat left running, and why (D-97)', async () => {
  const card = async (output: object) => {
    const iii = { call: async () => ({ activity: { name: 'Build the shop site' } }), addConnectionStateListener: () => () => undefined }
    const box = document.createElement('div')
    const root = createRoot(box)
    await act(async () => root.render(createCardRenderer({ iii } as unknown as Host).tryRender({ functionId: 'control-plane::commands::execute', input: {}, output } as unknown as FunctionCallMessage)))
    const text = box.textContent
    act(() => root.unmount())
    return text
  }
  const web = { activity_id: 'web', name: 'shop-api', status: 'refused', reason: 'provider_unavailable', message: 'The provider of this activity is not connected.' }
  expect(await card({ command_id: 'c', action: 'stop', status: 'partial', results: [{ activity_id: 'wf', status: 'completed' }, web] })).toContain("shop-api: its worker isn't connected.")
  // No name from an older machine, and a code no one has words for: neither is shown raw.
  const bare = await card({ command_id: 'c', action: 'stop', status: 'failed', results: [{ activity_id: 'x', status: 'refused', reason: 'odd_code' }] })
  expect(bare).toContain("Not done")
  expect(bare).toContain("Its worker didn't say why.")
  // What it deleted is said apart, and a list the agent has to show first ran nothing (D-189).
  const done = (activity_id: string, effect?: string) => ({ activity_id, status: 'completed', effect })
  expect(await card({ command_id: 'c', action: 'stop', status: 'completed', results: [done('a'), done('b'), done('s', 'deleted')] })).toContain('Stopped 2 · deleted 1 schedule')
  expect(await card({ status: 'SHOW_FIRST', message: 'Nothing ran yet: …' })).toContain('Nothing ran yet')
  // A call that was refused did answer (D-220).
  const refused = await card({ error: { kind: 'function_error', message: 'missing field `preview_id`' } })
  expect(refused).toContain('Nothing ran yet')
  expect(refused).not.toContain('It did not answer')
})

it('the card of a fix put live from the chat says that it is on its way, not that it is done (D-234)', async () => {
  const iii = { call: async () => ({}), addConnectionStateListener: () => () => undefined }
  const box = document.createElement('div')
  const root = createRoot(box)
  const message = { functionId: 'control-plane::attention::respond', input: { item_id: 'i', action_id: 'deploy' }, output: { status: 'completed', message: 'It is going live now.' } } as unknown as FunctionCallMessage
  await act(async () => root.render(createCardRenderer({ iii } as unknown as Host).tryRender(message)))
  expect(box.textContent).toContain('Going live now')
  expect(box.textContent).not.toContain('Done')
  act(() => root.unmount())
})

it('the card of what the agent answered says when every question was left to it (D-293)', async () => {
  const iii = { call: async () => ({}), addConnectionStateListener: () => () => undefined }
  const box = document.createElement('div')
  const root = createRoot(box)
  const title = async (answers: (string | null)[]) => {
    const message = { functionId: 'control-plane::attention::respond', input: { item_id: 'i', action_id: 'answer', input: { answers } }, output: { status: 'completed' } } as unknown as FunctionCallMessage
    await act(async () => root.render(createCardRenderer({ iii } as unknown as Host).tryRender(message)))
    return box.querySelector('b')?.textContent
  }
  expect(await title([null, null])).toBe('Left to the agent')
  expect(await title([null, 'staging'])).toBe('Answered')
  act(() => root.unmount())
})

it("a card of the chat opens all an agent's command would touch", async () => {
  const stop = { ...item, id: 'c', source: 'control-plane', title: 'An agent wants to stop 8 activities', subject: { type: 'command', value: 'stop' }, call: { function_id: null, words: 'Stop “Dev server” and 7 more', arguments: null, asked_by: null, cut: true } }
  const iii = { call: async (fn: string) => (fn === 'control-plane::attention::get' ? { ...stop, call: { ...stop.call, will_apply: [{ activity_id: 'x', name: 'Dev server', kind: 'shell.job', project_id: null }] } } : { projects: [] }), addConnectionStateListener: () => () => undefined }
  const message = { functionId: 'control-plane::attention::list', input: {}, output: { items: [stop] } } as unknown as FunctionCallMessage
  const box = document.createElement('div')
  const root = createRoot(box)
  await act(async () => root.render(createCardRenderer({ iii } as unknown as Host).tryRender(message)))
  await act(async () => [...box.querySelectorAll('button')].find((b) => b.textContent === 'See all of it')?.click())
  expect([...box.querySelectorAll('li')].map((li) => li.textContent)).toEqual(['Dev serverNo project'])
  act(() => root.unmount())
})

it('a card of the chat answers several questions of one request together (D-280)', async () => {
  const sent: unknown[] = []
  const iii = { call: async (fn: string, input: unknown) => (fn === 'control-plane::attention::respond' && sent.push(input), { status: 'completed' }), addConnectionStateListener: () => () => undefined }
  const questions = [{ header: 'Region', question: 'Which region?', options: [{ label: 'us' }, { label: 'sa' }] }, { header: 'TLS', question: 'Use TLS?', options: [{ label: 'Yes' }, { label: 'No' }] }]
  const asks = { ...item, id: 'q', kind: 'question', title: 'Agent session has a question', description: '2 questions: Region, TLS', call: undefined, actions: [{ id: 'answer', label: 'Answer', input: { type: 'questions', questions } }, { id: 'dismiss', label: 'Dismiss' }] }
  const box = document.createElement('div')
  const root = createRoot(box)
  await act(async () => root.render(createCardRenderer({ iii } as unknown as Host).tryRender({ functionId: 'control-plane::attention::list', input: {}, output: { items: [asks] } } as unknown as FunctionCallMessage)))
  const press = (name: string) => act(async () => [...box.querySelectorAll('button')].find((b) => b.textContent === name)?.click())
  const choose = (label: string) => act(async () => [...box.querySelectorAll('label')].find((l) => l.textContent === label)?.querySelector('input')?.click())
  expect(box.textContent).toContain('2 questions: Region, TLS')
  await press('Answer')
  await choose('sa')
  await press('Next')
  await choose('Yes')
  expect(sent).toEqual([])
  await press('Send 2 answers')
  expect(sent).toEqual([{ item_id: 'q', action_id: 'answer', input: { answers: ['sa', 'Yes'] } }])
  expect(box.textContent).toContain('Done')
  act(() => root.unmount())
})
