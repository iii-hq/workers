// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { ModelPicker } from '../ModelPicker'

const net = vi.hoisted(() => ({
  asked: 0,
  answer: undefined as ((isThere: boolean) => void) | undefined,
}))
vi.mock('./opened', async () => {
  net.asked += 1
  const isThere = await new Promise<boolean>((resolve) => {
    net.answer = resolve
  })
  if (!isThere) throw new Error('offline')
  return vi.importActual('./opened')
})

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
Element.prototype.scrollIntoView = () => {}
Element.prototype.scrollTo = () => {}
vi.stubGlobal(
  'ResizeObserver',
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
  },
)

// Read once before, so that the test waits for its own answer only.
beforeAll(() => vi.importActual('./opened'))

let host: HTMLDivElement
let root: Root
beforeEach(() => {
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

const popup = () => document.querySelector('[aria-label="Choose model"]')
const trigger = () =>
  document.querySelector<HTMLElement>('[data-model-picker-trigger]')
const click = () => act(async () => trigger()?.click())
const answer = (isThere: boolean) =>
  act(async () => {
    await vi.waitFor(() => expect(net.answer).toBeDefined())
    net.answer?.(isThere)
    net.answer = undefined
    await new Promise((resolve) => setTimeout(resolve, 50))
  })

it('loads what it shows when it is opened, and tries again after it failed', async () => {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ModelPicker
          value="a::sol"
          options={[{ id: 'a::sol', label: 'Sol' }]}
          providers={[]}
          thinkingLevel="default"
          onChange={() => {}}
          onThinkingLevelChange={() => {}}
        />
      </TooltipProvider>,
    ),
  )
  expect(trigger()?.textContent).toContain('Sol')
  expect(net.asked).toBe(0)

  await click()
  expect(popup()).toBeNull()
  await answer(false)
  expect(popup()?.querySelector('[role="alert"]')?.textContent).toMatch(
    /open it again/,
  )

  await click()
  await click()
  await answer(true)
  await vi.waitFor(() =>
    expect(popup()?.querySelector('[data-model-option="a::sol"]')).toBeTruthy(),
  )
})
