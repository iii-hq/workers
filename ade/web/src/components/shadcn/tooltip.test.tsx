// @vitest-environment jsdom
import { PreviewCard } from '@base-ui/react/preview-card'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useFreeEscape } from '@/hooks/use-free-escape'
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from './tooltip'

let root: Root
let host: HTMLDivElement
const onOpenChange = vi.fn()

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  onOpenChange.mockReset()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  await act(async () =>
    root.render(
      <TooltipProvider>
        <Tooltip defaultOpen onOpenChange={onOpenChange}>
          <TooltipTrigger>Attach</TooltipTrigger>
          <TooltipContent>Attach a file</TooltipContent>
        </Tooltip>
      </TooltipProvider>,
    ),
  )
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const isOpen = () =>
  document.querySelector('[data-slot="tooltip-content"][data-open]') !== null

// Prevents: a hint nobody asked for taking the Escape that stops the agent.
it.each([
  ['the page', () => document.body],
  ['its own button', () => host.querySelector('button') as HTMLElement],
])('Escape on %s closes it and is still free', async (_where, target) => {
  expect(isOpen()).toBe(true)
  const heard: boolean[] = []
  const listener = (event: Event) => heard.push(event.defaultPrevented)
  window.addEventListener('keydown', listener)
  await act(async () => {
    target().dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'Escape',
        bubbles: true,
        cancelable: true,
      }),
    )
  })
  window.removeEventListener('keydown', listener)
  expect(heard).toEqual([false])
  expect(isOpen()).toBe(false)
  expect(onOpenChange).toHaveBeenCalledExactlyOnceWith(false, expect.anything())
})

// A picture's preview in a reply: it opens by itself as well.
it('a preview leaves the Escape free, too', async () => {
  function Preview() {
    return (
      <PreviewCard.Root defaultOpen {...useFreeEscape()}>
        <PreviewCard.Trigger>photo.png</PreviewCard.Trigger>
        <PreviewCard.Portal>
          <PreviewCard.Positioner>
            <PreviewCard.Popup data-preview="">The picture</PreviewCard.Popup>
          </PreviewCard.Positioner>
        </PreviewCard.Portal>
      </PreviewCard.Root>
    )
  }
  await act(async () => root.render(<Preview />))
  expect(document.querySelector('[data-preview][data-open]')).not.toBeNull()
  const event = new KeyboardEvent('keydown', {
    key: 'Escape',
    bubbles: true,
    cancelable: true,
  })
  await act(async () => {
    document.body.dispatchEvent(event)
  })
  expect(event.defaultPrevented).toBe(false)
  expect(document.querySelector('[data-preview][data-open]')).toBeNull()
})
