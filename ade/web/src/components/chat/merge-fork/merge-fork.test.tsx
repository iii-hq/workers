// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { setMentionSessionOpener } from '@/lib/mentions/open-session'
import { iiiMentionRuntime, setMentionRuntime } from '@/lib/mentions/runtime'
import { entrySegments } from '@/lib/sessions/entry-mapper'
import type { Conversation, SystemMessage } from '@/types/chat'
import { SystemNotice } from '../SystemNotice'
import { useMergeFork } from './use-merge-fork'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: async () => ({ call }),
}))

let container: HTMLDivElement
let root: Root
let known: string[]
const opened = vi.fn()
let forgetOpener: () => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  known = ['fork']
  setMentionRuntime({
    listProviders: async () => [
      {
        v: 1,
        name: 'session',
        label: 'Sessions',
        icon: 'session',
        search: 'session::mention::search',
        getFunctionId: 'session::mention::get',
      },
    ],
    search: async () => [],
    get: async (_provider, id) =>
      known.includes(id)
        ? { id, label: 'Live fork title', open: { session: id } }
        : null,
  })
  setChatCapabilitiesForTests({ mergeFork: true })
  forgetOpener = setMentionSessionOpener(opened)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  forgetOpener()
  setMentionRuntime(iiiMentionRuntime)
  setChatCapabilitiesForTests(null)
  call.mockReset()
  opened.mockReset()
  vi.unstubAllGlobals()
})

async function settle() {
  for (let i = 0; i < 4; i++) {
    await act(async () => {
      await new Promise<void>((resolve) => setTimeout(resolve, 0))
    })
  }
}
async function render(node: ReactNode) {
  await act(async () => root.render(node))
  await settle()
}
function button(text: string): HTMLButtonElement {
  const found = [...document.querySelectorAll('button')].find(
    (b) => b.textContent?.trim() === text,
  )
  if (!found) throw new Error(`no button "${text}"`)
  return found
}
async function click(element: HTMLElement) {
  await act(async () => element.click())
  await settle()
}

const TEXT =
  'A fork was merged.\n<merged_fork>\n<mentions>x</mentions>\n</merged_fork>'
function mergedNote(omitted = 0): SystemMessage {
  const [message] = entrySegments({
    entry_id: 'e_merge_1',
    custom: {
      custom_type: 'model_notice',
      data: {
        kind: 'fork-merged',
        text: TEXT,
        fork: { session_id: 'fork', title: 'Old title' },
        messages: 2,
        omitted,
        timestamp: 7,
      },
    },
  })
  return message as SystemMessage
}

describe('the merged row', () => {
  it('names the fork by its live title, opens it, and shows what the agent reads', async () => {
    const message = mergedNote()
    expect(message.content).toBe('Merged from Old title')
    expect(message.createdAt).toBe(7)
    await render(<SystemNotice message={message} />)
    const row = container.querySelector('[data-message-role="merged-fork"]')
    expect(row?.textContent).toContain('Merged from')
    expect(row?.textContent).toContain('Live fork title')
    expect(row?.textContent).toContain('2 messages')
    expect(row?.textContent).not.toContain('left out')
    expect(row?.textContent).not.toContain('<merged_fork>')

    await click(button('Show text'))
    expect(row?.querySelector('pre')?.textContent).toBe(TEXT)

    const pill = row?.querySelector<HTMLElement>('[data-worker-mention]')
    if (!pill) throw new Error('no pill')
    await click(pill)
    expect(opened).toHaveBeenCalledWith('fork')
  })

  it('says how much was left out', async () => {
    await render(<SystemNotice message={mergedNote(13)} />)
    expect(container.textContent).toContain('13 items left out or cut')
    await render(<SystemNotice message={mergedNote(1)} />)
    expect(container.textContent).toContain('1 item left out or cut')
  })

  it('keeps the title of a fork that was deleted, without a link', async () => {
    known = []
    const message = mergedNote()
    if (message.note?.mergedFork) message.note.mergedFork.sessionId = 'gone'
    await render(<SystemNotice message={message} />)
    expect(container.textContent).toContain('Old title')
    expect(container.querySelector('[data-worker-mention]')).toBeNull()
  })
})

const source = { id: 'main', title: 'Fix login' } as Conversation
function fork(extra: Partial<Conversation> = {}): Conversation {
  return {
    id: 'fork',
    title: 'Try cookies',
    model: null,
    messages: [],
    forkedFrom: 'main',
    createdAt: 1,
    updatedAt: 1,
    ...extra,
  }
}
const rowClicked = vi.fn()
function Row({
  conversation,
  into = source,
}: {
  conversation: Conversation
  into?: Conversation
}) {
  const merge = useMergeFork(conversation, [into])
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions lint/a11y/useKeyWithClickEvents: stands in for a row that opens on click
    <div onClick={rowClicked}>
      {merge ? <output>{merge.label}</output> : null}
      <button
        type="button"
        onClick={(event) => {
          event.stopPropagation()
          merge?.request()
        }}
      >
        ask
      </button>
      {merge?.dialog}
    </div>
  )
}

describe('the merge action', () => {
  it('is offered on a fork only', async () => {
    await render(<Row conversation={fork()} />)
    expect(container.querySelector('output')?.textContent).toBe(
      'Merge into Fix login',
    )
    await render(<Row conversation={fork({ forkedFrom: undefined })} />)
    expect(container.querySelector('output')).toBeNull()
    await render(
      <Row
        conversation={fork({ sessionMetadata: { side_chat_of: 'main' } })}
      />,
    )
    expect(container.querySelector('output')).toBeNull()
    await act(async () => setChatCapabilitiesForTests({ mergeFork: false }))
    await render(<Row conversation={fork()} />)
    expect(container.querySelector('output')).toBeNull()
  })

  it('is not offered when the source can never take it', async () => {
    for (const into of [
      { ...source, harness: 'acp-codex' },
      { ...source, sessionMetadata: { read_only: true } },
    ]) {
      await render(<Row conversation={fork()} into={into} />)
      expect(container.querySelector('output')).toBeNull()
    }
    await render(
      <Row conversation={fork()} into={{ ...source, harness: 'iii' }} />,
    )
    expect(container.querySelector('output')).not.toBeNull()
  })

  it('asks, merges, and opens the source', async () => {
    rowClicked.mockReset()
    call.mockResolvedValue({ session_id: 'main', messages: 2, omitted: 0 })
    await render(<Row conversation={fork()} />)
    await click(button('ask'))
    expect(call).not.toHaveBeenCalled()
    await click(button('Merge'))
    expect(call).toHaveBeenCalledWith('harness::merge-fork', {
      session_id: 'fork',
    })
    expect(opened).toHaveBeenCalledWith('main')
    expect(rowClicked).not.toHaveBeenCalled()
  })

  it('stays open with the refusal as the harness worded it', async () => {
    call.mockRejectedValue(
      new Error(
        'handler error: {"code":"merge_refused","reason":"source_running","message":"“Fix login” is still working."}',
      ),
    )
    await render(<Row conversation={fork()} />)
    await click(button('ask'))
    await click(button('Merge'))
    expect(document.querySelector('[role="alert"]')?.textContent).toBe(
      '“Fix login” is still working.',
    )
    expect(opened).not.toHaveBeenCalled()
    button('Retry merge')
  })
})
