// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { GrantsDialog } from './GrantsDialog'

/** What runs without asking, over the workers that keep it. */

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  functions: new Set<string>(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/lib/function-presence', () => ({
  functionRegistered: async (id: string) => mocks.functions.has(id),
}))

const grant = (function_id: string) => ({
  function_id,
  granted_at: 1,
  granted_by: 'user_click',
})
let rules: object[]
let root: Root
let host: HTMLDivElement
const onChanged = vi.fn()

const show = (over: { busy?: boolean; claudeCode?: boolean } = {}) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <GrantsDialog
          open
          onOpenChange={() => {}}
          chats={[
            { sessionId: 's' },
            { sessionId: 'child', subagent: 'Docs reader' },
          ]}
          claudeCode
          busy={false}
          onChanged={onChanged}
          onEditDefaults={() => {}}
          {...over}
        />
      </TooltipProvider>,
    ),
  )
const button = (label: string) =>
  document.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)
const called = (id: string) =>
  mocks.call.mock.calls
    .filter(([name]) => name === id)
    .map(([, input]) => input)

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  rules = [
    { id: 'r1', text: 'Bash(npm test:*)', behavior: 'allow', state: 'active' },
    { id: 'r2', text: 'Bash(rm:*)', behavior: 'deny', state: 'active' },
  ]
  mocks.functions = new Set([
    'approval::get-settings',
    'harness::limits::get',
    'claude-code::permissions::list',
  ])
  mocks.call.mockImplementation(async (id: string, input: { id?: string }) => {
    switch (id) {
      case 'approval::get-settings': {
        const own = (input as { session_id: string }).session_id === 's'
        return {
          settings: {
            mode: 'manual',
            approved_always: [grant(own ? 'shell::exec' : 'web::fetch')],
            always_allow: own ? [grant('coder::search')] : [],
          },
        }
      }
      case 'harness::limits::get':
        return { always: ['notes::add'] }
      case 'claude-code::permissions::list':
        return { groups: [{ title: 'Project', removable: true, rules }] }
      case 'claude-code::permissions::remove':
        rules = []
        return { removed: true }
      default:
        return {}
    }
  })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

it('lists what every worker lets through, and no rule that denies', async () => {
  await show()
  const text = document.body.textContent ?? ''
  for (const rule of [
    'shell::exec',
    'web::fetch',
    'coder::search',
    'notes::add',
    'Bash(npm test:*)',
  ])
    expect(text).toContain(rule)
  expect(text).toContain('Sub-agent · Docs reader')
  expect(text).not.toContain('Bash(rm:*)')
})

it('takes one rule back and reads the list again', async () => {
  await show()
  await act(async () => button('Remove Bash(npm test:*)')?.click())
  expect(called('claude-code::permissions::remove')).toEqual([
    { session_id: 's', id: 'r1' },
  ])
  expect(onChanged).toHaveBeenCalled()
  expect(document.body.textContent).not.toContain('Bash(npm test:*)')
})

it('takes a sub-agent’s grant out of the sub-agent’s own chat', async () => {
  await show()
  await act(async () => button('Remove web::fetch')?.click())
  expect(called('approval::clear-settings')).toEqual([{ session_id: 'child' }])
})

// The gate keeps no record of the chat for a moment while one is taken out.
it('waits for the agent to stop before it writes the gate’s record', async () => {
  await show({ busy: true })
  expect(button('Remove shell::exec')?.disabled).toBe(true)
  expect(button('Remove coder::search')?.disabled).toBe(false)
  expect(button('Remove Bash(npm test:*)')?.disabled).toBe(false)
})

it('says so when part of the list could not be read', async () => {
  const answer = mocks.call.getMockImplementation()
  mocks.call.mockImplementation(async (id: string, input: object) => {
    if (id === 'harness::limits::get') throw new Error('away')
    return answer?.(id, input)
  })
  await show()
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'could not be read',
  )
  expect(document.body.textContent).toContain('shell::exec')
})

it('asks Claude Code only for a chat of its own', async () => {
  await show({ claudeCode: false })
  expect(called('claude-code::permissions::list')).toEqual([])
})
