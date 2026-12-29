// @vitest-environment jsdom
import {
  parseTracesViewState,
  type TracesView,
  type TracesViewState,
} from '@iii-dev/traces-ui'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { readPanelState } from '@/lib/panel-state'
import { type TracesAsk, TracesAsksContext } from '@/lib/traces-ask'
import { TracesV2 } from '.'

type Props = ComponentProps<typeof TracesView>

const view = vi.hoisted(() => ({ props: undefined as unknown, starts: 0 }))

vi.mock('@iii-dev/traces-ui', async (original) => {
  const { useState } = await import('react')
  return {
    ...(await original<typeof import('@iii-dev/traces-ui')>()),
    TracesView: (props: Props) => {
      view.props = props
      useState(() => {
        view.starts += 1
      })
      return (
        <>
          {props.header}
          <input aria-label="search traces" />
        </>
      )
    },
  }
})
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtxOptional: () => null,
}))

const errors: TracesAsk = { id: '1', filter: { status: 'error' } }
const slow: TracesAsk = {
  id: '2',
  filter: { operation: 'shop', last_minutes: 60 },
}
const state = (filters: TracesViewState['list']['filters'], search = '') => ({
  list: {
    groupBy: 'none',
    hiddenFunctions: [],
    label: { mode: 'attribute' as const, attribute: 'iii.tag.message' },
    filters,
  },
  viewId: null,
  search,
  detail: 'timeline' as const,
})
const mine = state({}, 'mine')

let root: Root
let home: HTMLElement
const drop = vi.fn()
const client = new QueryClient()
const props = () => view.props as Props
const text = () => home.textContent ?? ''
const now = () => props().initialState?.list.filters

async function render(
  chatId: string | null,
  byChat: Record<string, TracesAsk> = {},
  visible = true,
) {
  await act(async () =>
    root.render(
      <TracesAsksContext.Provider value={{ byChat, drop }}>
        <QueryClientProvider client={client}>
          <TracesV2 chatId={chatId} visible={visible} />
        </QueryClientProvider>
      </TracesAsksContext.Provider>,
    ),
  )
}
/** The page goes and opens again: another chat was here, or a reload. */
async function open(...args: Parameters<typeof render>) {
  await act(async () => root.unmount())
  root = createRoot(home)
  await render(...args)
}
const change = (next: TracesViewState) =>
  act(async () => props().onStateChange?.(next))
const press = (label: string) =>
  act(async () => {
    const found = [...home.querySelectorAll('button')].find(
      (button) => button.textContent === label,
    )
    if (!found) throw new Error(`no button ${label} in: ${text()}`)
    found.click()
  })
const leave = () =>
  act(async () => (document.activeElement as HTMLElement).blur())

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.sessionStorage.clear()
  window.localStorage.clear()
  drop.mockClear()
  view.starts = 0
  home = document.body.appendChild(document.createElement('div'))
  root = createRoot(home)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('shows what the agent filtered, says so, and goes back to yours', async () => {
  await render('a')
  await change(mine)
  await render('a', { a: errors })
  expect(now()).toMatchObject({ status: 'error' })
  expect(props().initialState?.search).toBe('')
  expect(text()).toContain('Filtered by the agent: status error')
  // Not something to put into one's own views.
  expect(props().canSaveViews).toBe(false)

  await press('Back to yours')
  expect(props().initialState).toEqual(mine)
  expect(props().canSaveViews).toBe(true)
  expect(text()).not.toContain('agent')
  expect(drop).toHaveBeenCalledExactlyOnceWith('a', '1')
  // The layout may still have it for a moment.
  await open('a', { a: errors })
  expect(props().initialState).toEqual(mine)
  expect(text()).not.toContain('agent')
})

it('goes back to Traces as it opens by itself when nothing was chosen', async () => {
  await render('a', { a: errors })
  await press('Back to yours')
  expect(props().initialState).toBeUndefined()
  await open('a')
  expect(props().initialState).toBeUndefined()
})

it('keeps saying it while any of it is on, over a reload and in a new window', async () => {
  await render('a', { a: slow })
  expect(text()).toContain('operation “shop”')
  await change(state({ status: 'ok', timeRangeMs: 3_600_000 }))
  expect(text()).toContain('Filtered by the agent: last hour')
  expect(text()).not.toContain('shop')
  // A field set back by hand is the person's.
  await change(state({ operationName: 'shop', timeRangeMs: 3_600_000 }))
  expect(text()).not.toContain('shop')

  await open('a', { a: slow })
  expect(now()).toMatchObject({ operationName: 'shop', timeRangeMs: 3_600_000 })
  expect(text()).toContain('Filtered by the agent: last hour')
  window.sessionStorage.clear()
  await open('a')
  expect(text()).toContain('Filtered by the agent: last hour')

  await change(state({ operationName: 'shop' }))
  expect(text()).not.toContain('Filtered by')
  expect(props().canSaveViews).toBe(true)
  // It was on once, and is not put on again.
  await open('a', { a: slow })
  expect(text()).not.toContain('Filtered by')
})

it('only offers it in a panel somebody is using', async () => {
  await render('a')
  await change(mine)
  const { starts } = view
  const field = home.querySelector('input')
  await act(async () => field?.focus())
  await render('a', { a: errors })
  expect(view.starts).toBe(starts)
  expect(document.activeElement).toBe(field)
  expect(text()).toContain('The agent has a filter for you: status error')
  expect(text()).not.toContain('Filtered by')
  // Leaving the panel changes nothing, nor does coming back.
  await leave()
  await render('a', { a: { ...errors } })
  await open('a', { a: errors })
  expect(props().initialState).toEqual(mine)
  // One offer, the newest.
  await act(async () => home.querySelector('input')?.focus())
  await render('a', { a: slow })
  expect(home.querySelectorAll('[role="status"]')).toHaveLength(1)
  await press('Show')
  expect(text()).toContain('Filtered by the agent: last hour, operation “shop”')
  await press('Back to yours')
  expect(props().initialState).toEqual(mine)
})

it('only offers it for a while after a finger was on it', async () => {
  const clock = vi.spyOn(performance, 'now').mockReturnValue(1_000)
  await render('a')
  await change(mine)
  // The browser takes a scroll over from the page: only moves are seen.
  const move = () =>
    act(async () => {
      home
        .querySelector('input')
        ?.dispatchEvent(new Event('touchmove', { bubbles: true }))
    })
  await move()
  clock.mockReturnValue(10_999)
  await render('a', { a: errors })
  expect(text()).toContain('The agent has a filter for you')
  expect(props().initialState).toEqual(mine)
  // Later nobody is there any more.
  clock.mockReturnValue(11_000)
  await render('a', { a: slow })
  expect(text()).toContain('Filtered by the agent: last hour')
})

it('only offers it under the pointer, and takes no for an answer', async () => {
  await render('a')
  await change(mine)
  vi.spyOn(HTMLElement.prototype, 'matches').mockImplementation(
    (selector) => selector === ':hover',
  )
  await render('a', { a: errors })
  expect(text()).toContain('The agent has a filter for you')
  await press('No, thanks')
  expect(drop).toHaveBeenCalledExactlyOnceWith('a', '1')
  expect(text()).not.toContain('agent')
  expect(props().initialState).toEqual(mine)
})

it('asks first once the person turned one down', async () => {
  await render('a', { a: errors })
  await press('Back to yours')
  await leave()
  await open('a', { a: slow })
  expect(text()).toContain('The agent has a filter for you')
  expect(now()).toBeUndefined()
  await press('Show')
  await leave()
  await render('a', { a: { ...errors, id: '3' } })
  expect(text()).toContain('Filtered by the agent: last hour')
  expect(text()).toContain('The agent has a filter for you: status error')
})

it('asks first once the person changed one, and keeps their change', async () => {
  await render('a', { a: errors })
  // The next turn was opened by the page: nobody's change.
  const on = state({ status: 'error' })
  await change({ ...on, detail: 'waterfall' })
  await render('a', { a: { ...errors, id: '2' } })
  expect(text()).not.toContain('The agent has')

  await change(state({ status: 'error' }, 'login'))
  await render('a', { a: { ...slow, id: '3' } })
  expect(text()).toContain('Filtered by the agent: status error')
  expect(text()).toContain('The agent has a filter for you')
  // Taken off by hand: no other browser is to put it on, nor the next call.
  await change(state({}, 'login'))
  expect(text()).toContain('is off')
  expect(text()).toContain('The agent has a filter for you')
  expect(drop).not.toHaveBeenCalled()
  await render('a', { a: { ...slow, id: '4' } })
  expect(text()).not.toContain('Filtered by')
  await open('a')
  expect(props().initialState).toEqual(state({}, 'login'))
})

it('can still go back once the filter was taken off by hand', async () => {
  await render('a')
  await change(mine)
  await render('a', { a: errors })
  await change(state({}))
  expect(text()).toContain('The agent’s filter is off.')
  expect(props().canSaveViews).toBe(true)
  // No other browser is to put it on.
  expect(drop).toHaveBeenCalledExactlyOnceWith('a', '1')
  // No to another one is no to that one only.
  const { starts } = view
  await render('a', { a: slow })
  await press('No, thanks')
  expect(view.starts).toBe(starts)
  expect(text()).not.toContain('has a filter')
  await press('Back to yours')
  expect(props().initialState).toEqual(mine)
  expect(text()).not.toContain('agent')

  // Or they go on from here.
  await leave()
  await render('a', { a: { ...slow, id: '4' } })
  await press('Show')
  await change(state({}))
  await change(state({}, 'next'))
  expect(text()).not.toContain('is off')
  expect(readPanelState('traces', 'a', parseTracesViewState)).toEqual(
    state({}, 'next'),
  )
})

it('can go back after the search was deleted letter by letter', async () => {
  await render('a')
  await change(mine)
  await render('a', { a: { id: '1', filter: { search: 'ab' } } })
  await change(state({}, 'a'))
  await change(state({}, ''))
  expect(text()).toContain('The agent’s filter is off.')
  await press('Back to yours')
  expect(props().initialState).toEqual(mine)
})

it('can go back after its trace was closed last, to an untouched page, too', async () => {
  const id = '0123456789abcdef0123456789abcdef'
  await render('a', {
    a: { id: '1', filter: { status: 'error', trace_id: id } },
  })
  await change({ ...state({}), trace: id })
  expect(text()).toContain('Opened by the agent: trace 01234567')
  await change({ ...state({}), trace: null })
  await press('Back to yours')
  expect(props().initialState).toBeUndefined()
})

it('only offers it while the person reads a trace they opened', async () => {
  await render('a', { a: errors })
  const on = state({ status: 'error' })
  await change({ ...on, trace: 'the failed call' })
  await render('a', { a: slow })
  expect(text()).toContain('Filtered by the agent: status error')
  expect(text()).toContain('The agent has a filter for you')
  // Reading it was no refusal.
  await change(on)
  await render('a', { a: { ...slow, id: '3' } })
  expect(text()).toContain('Filtered by the agent: last hour')
})

it('remembers a no in a browser that keeps nothing', async () => {
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('blocked')
  })
  await render('a', { a: errors })
  await press('Back to yours')
  await leave()
  await render('a', { a: slow })
  expect(text()).toContain('The agent has a filter for you')
  expect(text()).not.toContain('Filtered by')
})

it('knows in every window that it was turned down in one', async () => {
  // Open since before, with nothing kept of its own.
  const other = document.body.appendChild(document.createElement('div'))
  const second = createRoot(other)
  const show = (byChat: Record<string, TracesAsk>) =>
    act(async () =>
      second.render(
        <TracesAsksContext.Provider value={{ byChat, drop }}>
          <QueryClientProvider client={client}>
            <TracesV2 chatId="a" />
          </QueryClientProvider>
        </TracesAsksContext.Provider>,
      ),
    )
  await show({})
  await render('a', { a: errors })
  await press('Back to yours')
  await leave()
  await show({ a: slow })
  expect(other.textContent).toContain('The agent has a filter for you')
  expect(other.textContent).not.toContain('Filtered by')
  await act(async () => second.unmount())
})

it('stays out of the Traces every chat shows when the panel becomes that', async () => {
  await render('a')
  await change(mine)
  await render('a', { a: errors })
  await render(null)
  expect(text()).not.toContain('agent')
  expect(props().initialState).toEqual(mine)
  await open(null)
  expect(props().initialState).toEqual(mine)
})

it('leaves the person’s own to a console that knows no agent', async () => {
  await render('a')
  await change(mine)
  await render('a', { a: errors })
  expect(readPanelState('traces', 'a', parseTracesViewState)).toEqual(mine)
})

it('has the person’s own to go back to after a second one', async () => {
  await render('a')
  await change(mine)
  await render('a', { a: errors })
  const id = '0123456789abcdef0123456789abcdef'
  // A trace alone goes over the person's list, not over the first filter.
  await render('a', { a: { id: '2', filter: { trace_id: id } } })
  expect(props().initialState).toEqual({ ...mine, trace: id })
  expect(text()).toContain('Opened by the agent: trace 01234567')
  // Nothing hidden: the list is the person's.
  expect(props().canSaveViews).toBe(true)
  await press('Back to yours')
  expect(props().initialState).toEqual(mine)
})

it('leaves other chats, the shared Traces and the keyboard alone', async () => {
  const box = document.body.appendChild(document.createElement('textarea'))
  box.focus()
  for (const chat of ['b', null]) {
    await open(chat, { a: errors })
    expect(text()).not.toContain('agent')
    expect(props().initialState).toBeUndefined()
  }
  await open('a', { a: errors })
  expect(text()).toContain('Filtered by the agent')
  expect(document.activeElement).toBe(box)
})

it('searches for an agent only while the panel is on screen', async () => {
  await render('a', { a: errors }, false)
  expect(text()).not.toContain('agent')
  expect(props().initialState).toBeUndefined()

  const hidden = vi.spyOn(document, 'visibilityState', 'get')
  hidden.mockReturnValue('hidden')
  await render('a', { a: errors })
  expect(props().initialState).toBeUndefined()
  hidden.mockReturnValue('visible')
  await act(async () => document.dispatchEvent(new Event('visibilitychange')))
  expect(now()).toMatchObject({ status: 'error' })

  await change(state({ status: 'error' }, 'login'))
  await render('a', { a: errors }, false)
  expect(home.childElementCount).toBe(0)
  await open('a', { a: errors }, false)
  expect(home.childElementCount).toBe(0)
  await render('a', { a: errors })
  expect(props().initialState?.search).toBe('login')
  expect(text()).toContain('Filtered by the agent')
})
