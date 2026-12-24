// @vitest-environment jsdom

import { writeDiffPrefs } from '@iii-workers/editor-prefs'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  forgetTurnsExcept,
  notePanelsBeside,
  setStandsAlone,
  useChangesAfterTurn,
} from './changes-after-turn'
import { resetPanelContextForTests, subscribePanelOpen } from './panel-context'

// The folder: `turn-changes.test.ts` asks a real Git.
const folder = vi.hoisted(() => ({
  read: vi.fn<(call: unknown, cwd: string) => Promise<unknown>>(),
  changed: vi.fn<(call: unknown, before: unknown) => Promise<boolean>>(),
}))
vi.mock('@/lib/turn-changes', () => ({
  readFolder: folder.read,
  changedAtLeast: folder.changed,
}))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

let changes: number
let alone: boolean
let visible: DocumentVisibilityState
let root: Root
const opened = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  changes = 0
  alone = true
  visible = 'visible'
  folder.read.mockImplementation(async (_, cwd) => ({ cwd, changes }))
  folder.changed.mockImplementation(
    async (_, before) => changes > (before as { changes: number }).changes,
  )
  setStandsAlone(() => alone)
  vi.spyOn(document, 'visibilityState', 'get').mockImplementation(() => visible)
  notePanelsBeside('chat', 'nothing')
  subscribePanelOpen(opened)
  writeDiffPrefs({ openChangesAfterTurn: true })
  root = createRoot(document.createElement('div'))
})

afterEach(async () => {
  await show({ running: false, completed: false })
  await act(async () => root.unmount())
  resetPanelContextForTests()
  opened.mockReset()
  folder.read.mockReset()
  folder.changed.mockReset()
  localStorage.clear()
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

type ChatProps = {
  chatId?: string
  cwd?: string | null
  running: boolean
  completed?: boolean
  sideChatOpen?: boolean
  off?: boolean
}
function Chat(props: ChatProps) {
  useChangesAfterTurn({
    chatId: 'chat',
    cwd: '/repo',
    completed: !props.running,
    sideChatOpen: false,
    off: false,
    ...props,
  })
  return null
}
const show = (props: ChatProps) =>
  act(async () => {
    root.render(<Chat key={props.chatId} {...props} />)
    await vi.advanceTimersByTimeAsync(0)
  })
const wait = (ms = 6000) => act(() => vi.advanceTimersByTimeAsync(ms))
const start = async () => {
  await show({ running: false })
  await show({ running: true })
}
const edit = () => {
  changes += 1
}

describe('the changes after a turn', () => {
  it('open beside the chat, and leave the cursor alone', async () => {
    await start()
    edit()
    await show({ running: false })
    await wait()
    expect(opened).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({
        pageId: 'ide',
        conversationId: 'chat',
        context: { type: 'source-control', cwd: '/repo' },
      }),
      { quiet: true },
    )
  })

  it('see files that land a moment after the turn', async () => {
    await start()
    await show({ running: false })
    await wait(1000)
    edit()
    await wait()
    expect(opened).toHaveBeenCalledOnce()
  })

  it('count a turn and the queued one right after it, whatever went wrong between', async () => {
    let fail = (_: Error) => {}
    folder.changed.mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          fail = reject
        }),
    )
    await start()
    edit()
    await show({ running: false })
    await wait(400)
    await show({ running: true })
    fail(new Error('too late'))
    await wait(0)
    await show({ running: false })
    await wait()
    expect(opened).toHaveBeenCalledOnce()
  })

  it('open beside a main chat, whatever its side chat does', async () => {
    const both = (running: boolean) =>
      act(async () => {
        root.render(
          <>
            <Chat running={running} />
            <Chat chatId="its side chat" running={!running} off />
          </>,
        )
        await vi.advanceTimersByTimeAsync(0)
      })
    await both(false)
    await both(true)
    edit()
    // The list of chats says so before the column does.
    forgetTurnsExcept(new Set())
    await both(false)
    await wait()
    expect(opened).toHaveBeenCalledOnce()
  })

  it('open when the chat was off screen for a while', async () => {
    await start()
    await show({ chatId: 'other', running: false })
    forgetTurnsExcept(new Set(['chat']))
    await show({ running: true })
    edit()
    await show({ running: false })
    await wait()
    expect(opened).toHaveBeenCalledOnce()
  })

  it.each([
    ['gets one', null],
    ['changes it', '/elsewhere'],
  ])('follow a chat that %s during the turn', async (_, first) => {
    await show({ running: false, cwd: first })
    await show({ running: true, cwd: first })
    await show({ running: true })
    edit()
    await show({ running: false })
    await wait()
    expect(opened.mock.calls[0]?.[0].context.cwd).toBe('/repo')
  })
})

describe('the changes stay closed', () => {
  const finish = async (last: Partial<ChatProps> = {}) => {
    edit()
    await show({ running: false, ...last })
    await wait()
    expect(opened).not.toHaveBeenCalled()
  }

  it('unless somebody asked for them, without a call', async () => {
    writeDiffPrefs({ openChangesAfterTurn: false })
    await start()
    await finish()
    expect(folder.read).not.toHaveBeenCalled()
  })

  it('when nothing changed, or nobody can tell', async () => {
    await start()
    await show({ running: false })
    await wait()
    folder.read.mockResolvedValue(null)
    await start()
    await finish()
    folder.read.mockRejectedValue(new Error('no such function'))
    await start()
    await finish()
  })

  it('beside something else, or an open side chat', async () => {
    alone = false
    await start()
    await finish()
    expect(folder.read).not.toHaveBeenCalled()
    alone = true
    await show({ running: false, sideChatOpen: true })
    await show({ running: true, sideChatOpen: true })
    await finish({ sideChatOpen: true })
  })

  it.each([
    ['closed', 'the IDE', ['nothing']],
    ['opened and closed', 'nothing', ['Traces', 'nothing']],
  ])('after the person %s a panel during the turn', async (_, at, then) => {
    notePanelsBeside('chat', at)
    await start()
    for (const panels of then) notePanelsBeside('chat', panels)
    // Leaving the chat for a moment doesn't forget it, nor another folder.
    await show({ chatId: 'other', running: false })
    await show({ running: true })
    await show({ running: true, cwd: '/repo/worktree' })
    await finish({ cwd: '/repo/worktree' })
  })

  it('after a panel was opened and closed when the turn was over', async () => {
    await start()
    await show({ running: false })
    await wait(400)
    notePanelsBeside('chat', 'Traces')
    notePanelsBeside('chat', 'nothing')
    await finish()
  })

  it('after Stop, a failure or an open question', async () => {
    await start()
    await finish({ completed: false })
  })

  it('in a window nobody looks at', async () => {
    visible = 'hidden'
    await start()
    await finish()
  })

  it('for a turn that ended while another chat was on screen', async () => {
    await start()
    await show({ chatId: 'other', running: false })
    await finish()
  })

  it('for such a turn, also when the next one runs already', async () => {
    await start()
    edit()
    await show({ chatId: 'other', running: false })
    forgetTurnsExcept(new Set())
    await show({ running: true })
    await show({ running: false })
    await wait()
    expect(opened).not.toHaveBeenCalled()
  })

  it('for a chat that was running already when it came on screen', async () => {
    await show({ running: true })
    await finish()
  })
})
