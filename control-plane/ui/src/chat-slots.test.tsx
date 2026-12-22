// @vitest-environment jsdom
import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => {
  const button = ({ acts: _, variant: _v, size: _s, ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { acts?: boolean; variant?: string; size?: string }) => <button {...p} />
  const plain = ({ children }: { children?: ReactNode }) => <span>{children}</span>
  const none = () => null
  return { Badge: plain, Button: button, Chip: plain, DropdownMenu: plain, DropdownMenuTrigger: plain, IconButton: button, Input: none, Kbd: plain, StatusPanel: none, Skeleton: none, Switch: none, DropdownMenuItem: button, DropdownMenuContent: plain, DropdownMenuSeparator: none, DropdownMenuLabel: plain }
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
