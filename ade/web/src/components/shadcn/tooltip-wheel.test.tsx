// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from './tooltip'

let root: Root
const changed = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  changed.mockClear()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

async function show(content: ReactNode) {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <Tooltip defaultOpen onOpenChange={(open) => changed(open)}>
          <TooltipTrigger>Rename</TooltipTrigger>
          <TooltipContent>{content}</TooltipContent>
        </Tooltip>
      </TooltipProvider>,
    ),
  )
  const hint = document.querySelector('[data-slot="tooltip-content"]')
  if (!hint) throw new Error('the tooltip is not open')
  return hint
}

const turnWheel = (over: Element, init: WheelEventInit = {}) =>
  act(async () => {
    over.dispatchEvent(
      new WheelEvent('wheel', { deltaY: 40, bubbles: true, ...init }),
    )
  })

it('closes when the wheel turns over it, so the list under it scrolls', async () => {
  await turnWheel(await show('Rename this chat'))
  expect(changed).toHaveBeenCalledExactlyOnceWith(false)
})

it('stays while the wheel zooms', async () => {
  await turnWheel(await show('Rename this chat'), { ctrlKey: true })
  expect(changed).not.toHaveBeenCalled()
})

it('stays while the wheel scrolls what is in it', async () => {
  const hint = await show(
    <div data-testid="files" style={{ overflowY: 'auto' }}>
      Many files
    </div>,
  )
  const files = hint.querySelector('[data-testid="files"]') as HTMLElement
  Object.defineProperty(files, 'scrollHeight', { value: 400 })
  Object.defineProperty(files, 'clientHeight', { value: 40 })
  await turnWheel(files)
  expect(changed).not.toHaveBeenCalled()
})

it('stays while text in it is marked', async () => {
  const hint = await show('Rename this chat')
  window.getSelection()?.selectAllChildren(hint)
  await turnWheel(hint)
  expect(changed).not.toHaveBeenCalled()
})

it('stays while a mark that began on the page ends in it', async () => {
  const hint = await show('Rename this chat')
  const page = document.body.insertBefore(
    document.createElement('p'),
    document.body.firstChild,
  )
  page.textContent = 'A chat'
  window.getSelection()?.setBaseAndExtent(page, 0, hint, 1)
  await turnWheel(hint)
  expect(changed).not.toHaveBeenCalled()
})

it('closes while the whole page is marked', async () => {
  const hint = await show('Rename this chat')
  window.getSelection()?.selectAllChildren(document.body)
  await turnWheel(hint)
  expect(changed).toHaveBeenCalledExactlyOnceWith(false)
})
