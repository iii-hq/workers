// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Message } from '@/types/chat'
import type { BackgroundItem } from './background/background-items'
import {
  BackgroundStore,
  BackgroundStoreContext,
} from './background/background-store'
import { MessageList } from './MessageList'

const T0 = 1_765_357_200_000

// A Bash call that left a shell running, then later calls in the same batch:
// three calls fold behind a head.
const started: Message = {
  id: 'fc_dev',
  role: 'function-call',
  functionCallId: 'toolu_dev',
  functionId: 'agent::execute',
  input: { command: 'npm run dev', run_in_background: true },
  output: {
    content: [
      { type: 'text', text: 'Command running in background with ID: b1.' },
    ],
  },
  createdAt: 1,
} as Message
const later: Message = {
  id: 'fc_later',
  role: 'function-call',
  functionCallId: 'toolu_later',
  functionId: 'engine::functions::list',
  input: {},
  output: { functions: [] },
  createdAt: 2,
} as Message
const last = {
  ...later,
  id: 'fc_last',
  functionCallId: 'toolu_last',
} as Message
const reply: Message = {
  id: 'a1',
  role: 'assistant',
  content: 'The dev server is up.',
  createdAt: 3,
} as Message

function shell(state: BackgroundItem['state']): BackgroundItem {
  return {
    id: 'b1',
    kind: 'shell',
    n: 1,
    toolCallId: 'toolu_dev',
    command: 'npm run dev',
    state,
    startedAtMs: T0,
    bytes: 0,
    ...(state === 'exited' ? { exitCode: 0, endedAtMs: T0 + 240_000 } : {}),
  }
}

/** A store holding one item, no engine behind it. */
function calls(item: BackgroundItem): BackgroundStore {
  const store = new BackgroundStore('s_1', 'claude-code')
  store.seed({ items: [item] })
  return store
}

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  Element.prototype.scrollTo ??= () => {}
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

describe('background calls in a folded batch', () => {
  const view = (value: BackgroundStore | null) => (
    <BackgroundStoreContext.Provider value={value}>
      <MessageList messages={[started, later, last, reply]} />
    </BackgroundStoreContext.Provider>
  )
  const call = '[data-message-id="fc_dev"]'

  it('keeps the call of a running shell, with its line, in sight', async () => {
    await act(() => root.render(view(calls(shell('running')))))
    expect(container.querySelector(call)).not.toBeNull()
    expect(
      container.querySelector('[data-background-chip="b1"]')?.textContent,
    ).toBe('Running in background · shell 1')
  })

  it('folds it away with the rest once the shell ended', async () => {
    await act(() => root.render(view(calls(shell('exited')))))
    expect(container.querySelector(call)).toBeNull()
  })

  it('folds it as before outside a followed conversation', async () => {
    await act(() => root.render(view(null)))
    expect(container.querySelector(call)).toBeNull()
    expect(container.querySelector('[data-background-chip]')).toBeNull()
  })
})

describe('a placeholder kept in sight by its running shell', () => {
  // A paged read elides the inside of a long run of calls: the row comes as
  // a placeholder with no arguments, which reads as a bare function id. A
  // folded batch that keeps it for its live shell fetches it, so the row
  // shows its title and command (acp-agents: never "agent::execute").
  const placeholder: Message = {
    id: 'e_dev:0',
    role: 'function-call',
    functionCallId: 'toolu_dev',
    functionId: 'agent::execute',
    input: undefined,
    unloaded: true,
    resultEntryId: 'e_dev_result',
    createdAt: 1,
  } as Message
  const view = (value: BackgroundStore, load: (ids: string[]) => undefined) => (
    <BackgroundStoreContext.Provider value={value}>
      <MessageList
        messages={[placeholder, later, last, reply]}
        onLoadActivityEntries={load}
      />
    </BackgroundStoreContext.Provider>
  )

  it('fetches its entry once while the shell runs', async () => {
    const load = vi.fn((_ids: string[]) => undefined)
    await act(() => root.render(view(calls(shell('running')), load)))
    expect(load).toHaveBeenCalledWith(['e_dev', 'e_dev_result'])
    await act(() => root.render(view(calls(shell('running')), load)))
    expect(load).toHaveBeenCalledTimes(1)
  })

  it('leaves it folded, and unfetched, once the shell ended', async () => {
    const load = vi.fn((_ids: string[]) => undefined)
    await act(() => root.render(view(calls(shell('exited')), load)))
    expect(load).not.toHaveBeenCalled()
  })
})
