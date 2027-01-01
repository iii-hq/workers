// @vitest-environment jsdom
import type { TracesView } from '@iii-dev/traces-ui'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TracesV2 } from '.'

type Props = ComponentProps<typeof TracesView>

const view = vi.hoisted(() => ({ props: undefined as unknown }))
const chats = vi.hoisted(() => [{ id: 'a' }, { id: 'b', status: 'working' }])

vi.mock('@iii-dev/traces-ui', async (original) => ({
  ...(await original<typeof import('@iii-dev/traces-ui')>()),
  TracesView: (props: unknown) => {
    view.props = props
    return null
  },
}))
// The chat used last is b, which is running.
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtxOptional: () => ({
    active: chats[1],
    activeId: 'b',
    conversations: chats,
    openConversation: () => {},
  }),
}))

let root: Root
const props = () => view.props as Props
async function show(chatId: string | null) {
  await act(async () => root.unmount())
  root = createRoot(document.createElement('div'))
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <TracesV2 chatId={chatId} />
      </QueryClientProvider>,
    ),
  )
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.sessionStorage.clear()
  window.localStorage.clear()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

it('knows its own chat only, whichever is used last or runs', async () => {
  await show('a')
  expect(props().sessions).toMatchObject({
    activeId: 'a',
    active: chats[0],
    sessions: [chats[0]],
  })
  // One the console doesn't have (yet) is still that chat, not all of them.
  await show('gone')
  expect(props().sessions).toMatchObject({
    activeId: 'gone',
    active: { id: 'gone' },
    sessions: [{ id: 'gone' }],
  })
  await show(null)
  expect(props().sessions).toMatchObject({ activeId: 'b', sessions: chats })
})

it('starts the way it was left, for each chat and for all', async () => {
  const state = (search: string) => ({
    list: {
      groupBy: 'none',
      hiddenFunctions: [],
      label: { mode: 'function' as const },
      filters: {},
    },
    viewId: null,
    search,
    detail: 'timeline' as const,
  })
  for (const chat of ['a', 'b', null]) {
    await show(chat)
    expect(props().initialState).toBeUndefined()
    props().onStateChange?.(state(`for ${chat}`))
  }
  for (const chat of ['a', 'b', null]) {
    await show(chat)
    expect(props().initialState).toEqual(state(`for ${chat}`))
  }
})
