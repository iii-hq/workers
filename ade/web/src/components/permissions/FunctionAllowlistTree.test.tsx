// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { FunctionAllowlistTree } from './FunctionAllowlistTree'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement

beforeEach(() => {
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

const click = async (element: Element | null | undefined) => {
  if (!(element instanceof HTMLElement)) throw new Error('nothing to click')
  await act(async () => element.click())
}

it('asks about each destructive function by default, and adds the others', async () => {
  const onAdd = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider delay={0}>
        <FunctionAllowlistTree
          functions={['mail::delete', 'mail::list', 'mail::send'].map((id) => ({
            id,
            description: '',
          }))}
          allowlist={new Set()}
          onAdd={onAdd}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )
  await click(document.querySelector('[aria-label="toggle all in mail"]'))
  expect(onAdd.mock.calls).toEqual([['mail::list']])

  const dialog = () => document.querySelector('[role="alertdialog"]')
  expect(dialog()?.textContent).toContain(
    'Allowlist a destructive function? (1 of 2)',
  )
  expect(dialog()?.textContent).toContain(
    'mail::delete matches the destructive-action policy (write, delete, exec, send, credentials), so in auto mode the agent runs it without asking. 1 more from your selection follows; Cancel stops there.',
  )
  await click(
    [...(dialog()?.querySelectorAll('button') ?? [])].find(
      (button) => button.textContent === 'Allowlist',
    ),
  )
  expect(onAdd.mock.calls).toEqual([['mail::list'], ['mail::delete']])
  expect(dialog()?.textContent).toContain('mail::send')
})
