// @vitest-environment jsdom

/** A call that no worker and no agent put into words: what its row says. */

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { resetFunctionTitlesForTests } from '@/lib/function-titles'
import type { FunctionCallMessage } from '@/types/chat'
import { FunctionCallCard } from './FunctionCallCard'

vi.mock('@/lib/functions-catalog', () => ({
  fetchFunctionsCatalog: async () => [
    { id: 'cron::skip', description: '', title: 'Skip only the next run' },
  ],
}))

let root: Root
let host: HTMLElement
const show = (over: Partial<FunctionCallMessage>) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <FunctionCallCard
          message={{
            id: 'm1',
            role: 'function-call',
            functionId: 'cron::skip',
            input: {},
            output: { content: [], details: {} },
            createdAt: 0,
            ...over,
          }}
        />
      </TooltipProvider>,
    ),
  )
const title = () => host.querySelector('.chat-tool-row__title')?.textContent

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  resetFunctionTitlesForTests()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

it("says the function's own title, else its id", async () => {
  await show({})
  expect(title()).toBe('Skip only the next run')
  await show({ description: 'No report tomorrow' })
  expect(title()).toBe('No report tomorrow')
  await show({ functionId: 'cron::other' })
  expect(title()).toBe('cron::other')
})

it('names a waiting call by its id, never by the title', async () => {
  // The title is known: a finished call asked for it.
  await show({})
  expect(title()).toBe('Skip only the next run')
  await show({ output: undefined, pendingApproval: true })
  expect(title()).toBe('cron::skip')
  expect(host.textContent).not.toContain('Skip only the next run')
  expect(host.textContent).not.toContain('Agent says')
})

it('says that a command failed, and how', async () => {
  const ended = (exit_code: number) => ({
    functionId: 'shell::exec',
    description: 'Run the tests',
    output: { content: [], details: { exit_code } },
  })
  const status = () =>
    host
      .querySelector('[data-function-status]')
      ?.getAttribute('data-function-status')
  await show(ended(1))
  expect(status()).toBe('error')
  expect(host.textContent).toContain('exit 1')
  await show(ended(0))
  expect(status()).toBe('done')
})
