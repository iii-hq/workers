// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  useConversationsCtx: vi.fn(),
  copy: vi.fn(),
  download: vi.fn(),
  withSubagents: vi.fn(),
  all: vi.fn(),
  save: vi.fn(),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: mocks.useConversationsCtx,
}))
vi.mock('@/lib/export-chat', () => ({
  copyChat: mocks.copy,
  downloadChat: mocks.download,
}))
vi.mock('@/lib/export-session-full', () => ({
  downloadChatWithSubagents: mocks.withSubagents,
}))
vi.mock('@/lib/export-all', () => ({ exportAllChats: mocks.all }))
vi.mock('@/lib/save-blob', () => ({ saveBlob: mocks.save }))
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, false],
}))
vi.mock('@/hooks/use-media-query', () => ({
  DESKTOP_POINTER_QUERY: '(hover: hover) and (pointer: fine)',
  useMediaQuery: () => false,
}))
vi.mock('@/components/sidebar/ConversationSidebar', () => ({
  ConversationSidebar: ({
    onExport,
    onExportAll,
  }: {
    onExport: (id: string, kind: string) => void
    onExportAll: () => void
  }) => (
    <>
      {['copy', 'download', 'download-with-subagents'].map((kind) => (
        <button
          key={kind}
          type="button"
          onClick={() => onExport('other', kind)}
        >
          {kind}
        </button>
      ))}
      <button type="button" onClick={onExportAll}>
        all
      </button>
    </>
  ),
}))
vi.mock('./ChatView', () => ({ ChatView: () => <div>Chat</div> }))

import { resetChatExport } from '@/hooks/use-chat-export'
import { ChatPanel } from './ChatPanel'

const conversation = (id: string): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: id === 'open',
  createdAt: 1,
  updatedAt: 1,
})

const zip = { blob: new Blob(['zip']), filename: 'iii-chats.zip' }
let root: Root
let host: HTMLDivElement

const button = (text: string) =>
  [...document.querySelectorAll('button')].find(
    (node) => node.textContent === text,
  )
const click = async (text: string) =>
  act(async () => {
    const match = button(text)
    if (!match) throw new Error(`Missing button: ${text}`)
    match.click()
  })
const alert = () => document.querySelector('[role="alert"]')

const mountPanel = () =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ChatPanel />
      </TooltipProvider>,
    ),
  )

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.copy.mockReset().mockResolvedValue(undefined)
  mocks.download.mockReset().mockResolvedValue(undefined)
  mocks.withSubagents.mockReset().mockResolvedValue([])
  mocks.all.mockReset().mockResolvedValue({ ...zip, missing: [] })
  mocks.save.mockReset()
  const open = conversation('open')
  mocks.useConversationsCtx.mockReturnValue({
    conversations: [open, conversation('other')],
    activeId: open.id,
    active: open,
    watchConversation: vi.fn(() => vi.fn()),
    remove: vi.fn(),
    createNew: vi.fn(),
    select: vi.fn(),
    rename: vi.fn(),
    backend: {},
    modelOptions: [],
    catalogLoading: false,
    connectionState: 'connected',
    missingConversationIds: new Set<string>(),
  })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await mountPanel()
})

afterEach(async () => {
  await act(async () => root.unmount())
  resetChatExport()
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const text = () => host.textContent ?? ''

describe('ChatPanel export of one chat', () => {
  it('exports the chat of the row, not the open one', async () => {
    const other = expect.objectContaining({ id: 'other' })
    await click('download')
    expect(mocks.download).toHaveBeenCalledExactlyOnceWith(other)
    await click('download-with-subagents')
    expect(mocks.withSubagents).toHaveBeenCalledExactlyOnceWith(other)
    expect(alert()).toBeNull()
  })

  it('says that a copy worked, for a moment', async () => {
    vi.useFakeTimers()
    await click('copy')
    expect(text()).toContain('Chat copied')
    await act(async () => vi.advanceTimersByTime(2_000))
    expect(text()).not.toContain('Chat copied')
  })

  it('says why an export failed, and tries the same one again', async () => {
    mocks.withSubagents.mockRejectedValueOnce(new Error('engine offline'))
    await click('download-with-subagents')
    expect(alert()?.textContent).toContain('Could not export this chat.')
    expect(alert()?.textContent).toContain('engine offline')
    await click('Try again')
    expect(mocks.withSubagents).toHaveBeenCalledTimes(2)
    expect(mocks.download).not.toHaveBeenCalled()
    expect(alert()).toBeNull()
  })

  it('lets a failed export be dismissed', async () => {
    mocks.copy.mockRejectedValueOnce(new Error('engine offline'))
    await click('copy')
    expect(alert()?.textContent).toContain('Could not copy this chat.')
    await click('Dismiss')
    expect(alert()).toBeNull()
  })

  it('names the sub-agents a file is without', async () => {
    mocks.withSubagents.mockResolvedValueOnce(['Planner'])
    await click('download-with-subagents')
    expect(alert()?.textContent).toContain('some items could not be read')
    expect(alert()?.textContent).toContain('Planner')
  })

  it('shows progress only for a slow export, and runs one at a time', async () => {
    vi.useFakeTimers()
    let finish!: () => void
    mocks.download.mockReturnValue(
      new Promise<void>((resolve) => {
        finish = resolve
      }),
    )
    await click('download')
    expect(text()).not.toContain('Exporting chat…')
    await act(async () => vi.advanceTimersByTime(400))
    expect(text()).toContain('Exporting chat…')
    await click('download')
    expect(mocks.download).toHaveBeenCalledTimes(1)
    await act(async () => finish())
    expect(text()).not.toContain('Exporting chat…')
  })
})

describe('ChatPanel export of all chats', () => {
  it('saves the zip', async () => {
    await click('all')
    expect(mocks.save).toHaveBeenCalledExactlyOnceWith(zip.blob, zip.filename)
    expect(alert()).toBeNull()
  })

  it('saves what could be read and names what could not', async () => {
    mocks.all.mockResolvedValueOnce({
      ...zip,
      missing: ['One', 'Two', 'Three', 'Four', 'Five'],
    })
    await click('all')
    expect(mocks.save).toHaveBeenCalledTimes(1)
    expect(alert()?.textContent).toContain('One, Two, Three and 2 more')
  })

  it('counts the chats, and saves nothing once cancelled', async () => {
    vi.useFakeTimers()
    let finish!: (value: unknown) => void
    mocks.all.mockImplementationOnce(({ onProgress }) => {
      onProgress({ done: 3, total: 15 })
      return new Promise((resolve) => {
        finish = resolve
      })
    })
    await click('all')
    await act(async () => vi.advanceTimersByTime(400))
    expect(text()).toContain('Exporting chats…')
    expect(text()).toContain('3 of 15')
    const { signal } = mocks.all.mock.calls[0][0] as { signal: AbortSignal }
    await click('Cancel')
    expect(signal.aborted).toBe(true)
    await act(async () => finish({ ...zip, missing: [] }))
    expect(mocks.save).not.toHaveBeenCalled()
    expect(text()).not.toContain('Exporting chats…')
    // The next one is not held back by the cancelled one.
    await click('all')
    expect(mocks.save).toHaveBeenCalledTimes(1)
  })

  it('goes on, and still says what is missing, when its pane closes', async () => {
    let finish!: (value: unknown) => void
    mocks.all.mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve
      }),
    )
    await click('all')
    await act(async () => root.unmount())
    await act(async () => finish({ ...zip, missing: ['Planner'] }))
    expect(mocks.save).toHaveBeenCalledTimes(1)
    root = createRoot(host)
    await mountPanel()
    expect(alert()?.textContent).toContain('Planner')
  })
})
