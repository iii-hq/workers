// @vitest-environment jsdom

import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Message } from '@/types/chat'
import type { ShowInTranscript } from './BackgroundItemView'
import type { BackgroundItem } from './background-items'
import {
  FIND_CALL_PAGES,
  type ShowBackgroundCallDeps,
  useShowBackgroundCall,
} from './use-show-background-call'

const shell: BackgroundItem = {
  id: 'b1',
  kind: 'shell',
  n: 1,
  toolCallId: 'toolu_dev',
  command: 'npm run dev',
  state: 'running',
  startedAtMs: 1,
  bytes: 0,
}

const callRow = (id: string, toolCallId: string): Message =>
  ({
    id,
    role: 'function-call',
    functionCallId: toolCallId,
    functionId: 'agent::execute',
    input: { command: 'npm run dev' },
    createdAt: 1,
  }) as Message

const text = (id: string): Message =>
  ({ id, role: 'assistant', content: 'ok', createdAt: 1 }) as Message

let container: HTMLDivElement
let root: Root
let show: ShowInTranscript
let drop: () => void

/**
 * A conversation whose history is paged: `pages[0]` is loaded, each
 * `loadOlder` puts the next page in front, like `loadOlderMessages`. While
 * `broken` is set, a read fails as `loadOlderMessages` fails (the error in
 * the history, the promise resolved, the window where it was), or with
 * `stall` resolves and moves nothing. A read waits for `gate`, if there is one.
 */
function Paged({
  pages,
  focus,
  openConversation,
  loadOlderSpy,
  broken,
  gate,
}: {
  pages: Message[][]
  focus: ShowBackgroundCallDeps['focus']
  openConversation?: ShowBackgroundCallDeps['openConversation']
  loadOlderSpy?: () => void
  broken?: { current: 'error' | 'stall' | null }
  gate?: Promise<void>
}) {
  const [loaded, setLoaded] = useState(1)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string>()
  const messages = pages.slice(0, loaded).reverse().flat()
  ;({ show, drop } = useShowBackgroundCall({
    sessionId: 's_root',
    messages,
    hasMore: loaded < pages.length,
    loadingOlder: loading,
    historyError: error,
    loadOlder: async () => {
      loadOlderSpy?.()
      setLoading(true)
      setError(undefined)
      await (gate ?? new Promise((resolve) => setTimeout(resolve, 0)))
      const fault = broken?.current ?? null
      if (fault === 'error') setError('The read timed out.')
      else if (fault === null) setLoaded((n) => n + 1)
      setLoading(false)
    },
    openConversation,
    focus,
  }))
  return null
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

/** Asks, then lets the pages load (each step its own act, so effects run). */
async function find(item: BackgroundItem) {
  let result: string | undefined
  await act(async () => {
    void show(item).then((found) => (result = found))
  })
  for (let i = 0; i < 200 && result === undefined; i++) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
  }
  return result
}

describe('useShowBackgroundCall', () => {
  it('lands on a loaded call at once', async () => {
    const focus = vi.fn()
    const loadOlderSpy = vi.fn()
    await act(() =>
      root.render(
        <Paged
          pages={[[text('a1'), callRow('fc_dev', 'toolu_dev')], [text('a0')]]}
          focus={focus}
          loadOlderSpy={loadOlderSpy}
        />,
      ),
    )
    expect(await find(shell)).toBe('shown')
    expect(focus).toHaveBeenCalledWith('fc_dev')
    expect(loadOlderSpy).not.toHaveBeenCalled()
  })

  it('is dropped while it still looks: it lands nowhere', async () => {
    const focus = vi.fn()
    const pages = [[text('a2')], [text('a1')], [callRow('fc_dev', 'toolu_dev')]]
    let arrive = () => {}
    const gate = new Promise<void>((resolve) => {
      arrive = resolve
    })
    await act(() =>
      root.render(<Paged pages={pages} focus={focus} gate={gate} />),
    )
    let result: string | undefined
    await act(async () => {
      void show(shell).then((found) => (result = found))
    })
    await act(async () => drop())
    // The page it was waiting for still comes.
    await act(async () => arrive())
    for (let i = 0; i < 10; i++) {
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0))
      })
    }
    expect(result).toBe('dropped')
    expect(focus).not.toHaveBeenCalled()
  })

  it('reads older pages until the call is there, then lands on it', async () => {
    const focus = vi.fn()
    const loadOlderSpy = vi.fn()
    await act(() =>
      root.render(
        <Paged
          pages={[
            [text('a3')],
            [text('a2')],
            [callRow('fc_dev', 'toolu_dev'), text('a1')],
            [text('a0')],
          ]}
          focus={focus}
          loadOlderSpy={loadOlderSpy}
        />,
      ),
    )
    expect(await find(shell)).toBe('shown')
    expect(loadOlderSpy).toHaveBeenCalledTimes(2)
    expect(focus).toHaveBeenCalledWith('fc_dev')
  })

  it("says missing when the history ends without it, and doesn't land anywhere", async () => {
    const focus = vi.fn()
    await act(() =>
      root.render(<Paged pages={[[text('a1')], [text('a0')]]} focus={focus} />),
    )
    expect(await find(shell)).toBe('missing')
    expect(focus).not.toHaveBeenCalled()
  })

  it(`gives up after ${FIND_CALL_PAGES} pages`, async () => {
    const loadOlderSpy = vi.fn()
    const pages = Array.from({ length: FIND_CALL_PAGES + 5 }, (_, i) => [
      text(`a${i}`),
    ])
    await act(() =>
      root.render(
        <Paged pages={pages} focus={vi.fn()} loadOlderSpy={loadOlderSpy} />,
      ),
    )
    expect(await find(shell)).toBe('missing')
    expect(loadOlderSpy).toHaveBeenCalledTimes(FIND_CALL_PAGES)
  })

  it('stops at a page that fails to load, says failed, and a new try goes on from there', async () => {
    const focus = vi.fn()
    const loadOlderSpy = vi.fn()
    const broken: { current: 'error' | 'stall' | null } = { current: 'error' }
    await act(() =>
      root.render(
        <Paged
          pages={[[text('a2')], [text('a1')], [callRow('fc_dev', 'toolu_dev')]]}
          focus={focus}
          loadOlderSpy={loadOlderSpy}
          broken={broken}
        />,
      ),
    )
    expect(await find(shell)).toBe('failed')
    expect(loadOlderSpy).toHaveBeenCalledTimes(1)
    expect(focus).not.toHaveBeenCalled()
    broken.current = null
    expect(await find(shell)).toBe('shown')
    expect(loadOlderSpy).toHaveBeenCalledTimes(3)
    expect(focus).toHaveBeenCalledWith('fc_dev')
  })

  it('stops at a read that moves nothing instead of asking the same page again', async () => {
    const loadOlderSpy = vi.fn()
    await act(() =>
      root.render(
        <Paged
          pages={[[text('a1')], [callRow('fc_dev', 'toolu_dev')]]}
          focus={vi.fn()}
          loadOlderSpy={loadOlderSpy}
          broken={{ current: 'stall' }}
        />,
      ),
    )
    expect(await find(shell)).toBe('failed')
    expect(loadOlderSpy).toHaveBeenCalledTimes(1)
  })

  it("opens a sub-agent's transcript for its item (transcript_session_id another session)", async () => {
    const focus = vi.fn()
    const openConversation = vi.fn()
    await act(() =>
      root.render(
        <Paged
          pages={[[callRow('fc_dev', 'toolu_dev')]]}
          focus={focus}
          openConversation={openConversation}
        />,
      ),
    )
    expect(
      await find({
        ...shell,
        transcriptSessionId: 's_child',
        subagentSessionId: 's_child',
      }),
    ).toBe('opened')
    expect(openConversation).toHaveBeenCalledWith('s_child')
    expect(focus).not.toHaveBeenCalled()
    // An item of this transcript is looked for here.
    expect(await find({ ...shell, transcriptSessionId: 's_root' })).toBe(
      'shown',
    )
    expect(focus).toHaveBeenCalledWith('fc_dev')
  })
})
