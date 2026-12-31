// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { ConversationSidebar } from './ConversationSidebar'

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const render = (onLoadMore?: () => Promise<void>) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={[
            {
              id: 'suite',
              title: 'Suite',
              kind: 'e2e',
              model: null,
              messages: [],
              hydrated: true,
              createdAt: 1,
              updatedAt: 1,
            },
          ]}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          onLoadMore={onLoadMore}
        />
      </TooltipProvider>,
    ),
  )
const button = () =>
  [...host.querySelectorAll('button')].find(
    (item) => item.textContent === 'Load more',
  )

it('offers Load more only while older chats are left', async () => {
  await render()
  expect(button()).toBeUndefined()
  // Even when the filter hides every listed chat: older ones may match.
  await render(async () => {})
  expect(host.textContent).toContain('No chats match these filters.')
  expect(button()).toBeDefined()
})

it('loads one page per press, and says when it could not', async () => {
  let fail!: (error: Error) => void
  const load = vi.fn(
    () =>
      new Promise<void>((_, reject) => {
        fail = reject
      }),
  )
  await render(load)
  await act(async () => button()?.click())
  await act(async () => button()?.click())
  expect(load).toHaveBeenCalledTimes(1)
  await act(async () => fail(new Error('offline')))
  expect(host.querySelector('[role=alert]')?.textContent).toBe(
    'Unable to load more chats. Try again.',
  )
  load.mockResolvedValueOnce(undefined)
  await act(async () => button()?.click())
  expect(load).toHaveBeenCalledTimes(2)
  expect(host.querySelector('[role=alert]')).toBeNull()
})
