// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { hashForChatWindow } from '@/hooks/use-hash-route'
import { followAddresses } from './app-shell'
import { beginChatSend } from './chat-sends'
import { setChatWindowSessionForTests } from './chat-window-identity'
import {
  forgetWhyStayed,
  LEAVING_WAIT_MS,
  type LeavingState,
  leaveWindow,
  saveDraftsWith,
  useLeavingWindow,
} from './chat-window-leaving'
import { becomeWindow, takeTargetAfterReload } from './chat-window-target'

let state: LeavingState
let root: Root
let go: ReturnType<typeof vi.fn<() => void>>
/** What a test left under way ends with it. */
let ends: (() => void)[]

function Probe() {
  state = useLeavingWindow()
  return null
}
const until = (end: () => void) => {
  ends.push(end)
  return end
}
const later = (ms = 0) => act(async () => vi.advanceTimersByTimeAsync(ms))
/** An editor beside the chat has changes: the browser would ask first. */
const editSomething = () => {
  const ask = (event: Event) => event.preventDefault()
  window.addEventListener('beforeunload', ask)
  return until(() => window.removeEventListener('beforeunload', ask))
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  // jsdom has no reload.
  vi.spyOn(console, 'error').mockImplementation(() => {})
  sessionStorage.clear()
  window.history.replaceState(null, '', '/#/chat/a')
  ends = []
  go = vi.fn()
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
})
afterEach(async () => {
  for (const end of ends) end()
  await later()
  await act(async () => forgetWhyStayed())
  await act(async () => root.unmount())
  setChatWindowSessionForTests(null)
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('a window that turns into another one', () => {
  it('goes at once with nothing under way', async () => {
    await act(async () => void leaveWindow(go))
    expect(go).toHaveBeenCalledOnce()
    expect(state).toEqual({ waiting: false, stayed: null })
  })

  it('waits for a message in any of its chats, then saves the drafts', async () => {
    const save = vi.fn(async () => {})
    until(saveDraftsWith(save))
    const settled = until(beginChatSend('beside'))
    await act(async () => void leaveWindow(go))
    await later(5_000)
    expect(state.waiting).toBe(true)
    expect(save).not.toHaveBeenCalled()
    expect(go).not.toHaveBeenCalled()
    settled()
    await later()
    // One that failed is back in the draft, which has to be saved after it.
    expect(save).toHaveBeenCalledOnce()
    expect(go).toHaveBeenCalledOnce()
  })

  it('waits for a message sent while the drafts were being saved', async () => {
    let saved = () => {}
    until(saveDraftsWith(() => new Promise((resolve) => (saved = resolve))))
    await act(async () => void leaveWindow(go))
    const settled = until(beginChatSend('a'))
    saved()
    await later()
    expect(go).not.toHaveBeenCalled()
    settled()
    await later()
    saved()
    await later()
    expect(go).toHaveBeenCalledOnce()
  })

  it.each([
    ['a message', 'a message is still being sent', () => beginChatSend('a')],
    [
      'a file',
      'a file or a draft is still being saved',
      () => saveDraftsWith(() => new Promise(() => {})),
    ],
  ])('stays, and says so, when %s takes too long', async (_, why, begin) => {
    const end = until(begin())
    await act(async () => void leaveWindow(go))
    await later(LEAVING_WAIT_MS)
    expect(state.waiting).toBe(false)
    expect(state.stayed).toContain(why)
    // Nor does it go later, when nobody expects it any more.
    end()
    await later(LEAVING_WAIT_MS)
    expect(go).not.toHaveBeenCalled()
  })

  it('says at once what waits for the person, without a wait', async () => {
    until(beginChatSend('a', 'you are still editing it.'))
    await act(async () => void leaveWindow(go))
    expect(state).toEqual({
      waiting: false,
      stayed: 'This window stays as it is: you are still editing it.',
    })
  })

  it('stays with the reason a draft could not be saved', async () => {
    until(
      saveDraftsWith(async () => {
        throw new Error('your draft could not be saved.')
      }),
    )
    await act(async () => void leaveWindow(go))
    expect(go).not.toHaveBeenCalled()
    expect(state.stayed).toContain('your draft could not be saved.')
  })

  it('goes where it was asked to go last', async () => {
    const settled = until(beginChatSend('a'))
    const other = vi.fn()
    await act(async () => {
      void leaveWindow(go)
      void leaveWindow(other)
    })
    settled()
    await later()
    expect(go).not.toHaveBeenCalled()
    expect(other).toHaveBeenCalledOnce()
  })
})

describe('the address and what waits for the main window', () => {
  const next = { kind: 'chat', id: 'a' } as const

  it('are as they were while something here is not saved', async () => {
    editSomething()
    // Said at once, not after waiting for something else.
    until(beginChatSend('a'))
    await act(async () => void becomeWindow('#/', next))
    expect(window.location.hash).toBe('#/chat/a')
    expect(takeTargetAfterReload()).toBeNull()
    expect(state.stayed).toContain('Save it or discard it first')
  })

  it('are as they were when that starts while the window waits', async () => {
    const settled = until(beginChatSend('a'))
    await act(async () => void becomeWindow('#/', next))
    editSomething()
    settled()
    await later()
    expect(window.location.hash).toBe('#/chat/a')
    expect(takeTargetAfterReload()).toBeNull()
  })

  it('change only once the window goes', async () => {
    const settled = until(beginChatSend('a'))
    await act(async () => void becomeWindow('#/', next))
    expect(window.location.hash).toBe('#/chat/a')
    settled()
    await later()
    expect(window.location.hash).toBe('#/')
    expect(takeTargetAfterReload()).toEqual(next)
  })

  it('has a step back to the chat before, none to a window left for good', async () => {
    const steps = window.history.length
    await act(async () => void becomeWindow(hashForChatWindow('b')))
    expect(window.location.hash).toBe('#/chat/b')
    expect(window.history.length).toBe(steps + 1)
    await act(async () => void becomeWindow('#/'))
    expect(window.location.hash).toBe('#/')
    expect(window.history.length).toBe(steps + 1)
  })
})

describe('an address another shell has', () => {
  /** The browser's own count of its steps, by address; jsdom has none. */
  let steps: string[]
  const goes = (work: () => void) =>
    act(async () => {
      const arrived = new Promise((resolve) =>
        window.addEventListener('hashchange', resolve, { once: true }),
      )
      work()
      await vi.advanceTimersByTimeAsync(10)
      await arrived
    })
  /** On chat `b`, two steps after chat `a`. */
  const boot = () => {
    setChatWindowSessionForTests('b')
    window.history.pushState(null, '', '/#/chat/b')
    steps = ['#/chat/a', '#/chat/b']
    until(followAddresses('chat:b'))
  }
  const counted = () =>
    vi.stubGlobal('navigation', {
      get currentEntry() {
        const { hash } = window.location
        return { key: hash, index: steps.indexOf(hash) }
      },
      entries: () => steps.map((key, index) => ({ key, index })),
    })

  it('is waited for after Back, and the window returns to its own step', async () => {
    counted()
    boot()
    until(beginChatSend('b'))
    await goes(() => window.history.back())
    expect(window.location.hash).toBe('#/chat/a')
    expect(state.waiting).toBe(true)
    await goes(() => void vi.advanceTimersByTimeAsync(LEAVING_WAIT_MS))
    expect(state.stayed).toContain('a message is still being sent')
    expect(window.location.hash).toBe('#/chat/b')
    // The step to the chat before is still there.
    await goes(() => window.history.back())
    expect(window.location.hash).toBe('#/chat/a')
  })

  it('typed in, leads back the other way', async () => {
    counted()
    boot()
    editSomething()
    steps.push('#/chat/c')
    await goes(() => {
      window.location.hash = '#/chat/c'
    })
    await later(50)
    expect(window.location.hash).toBe('#/chat/b')
    expect(state.stayed).toContain('Save it or discard it first')
  })

  it('gives way to its own where an address typed after Back cut that step off', async () => {
    counted()
    boot()
    until(beginChatSend('b'))
    await goes(() => window.history.back())
    steps = ['#/chat/a', '#/chat/c']
    await goes(() => {
      window.location.hash = '#/chat/c'
    })
    await later(LEAVING_WAIT_MS)
    expect(state.stayed).toContain('a message is still being sent')
    expect(window.location.hash).toBe('#/chat/b')
  })

  it('gives way to its own where the browser counts no steps', async () => {
    boot()
    editSomething()
    await goes(() => window.history.back())
    expect(window.location.hash).toBe('#/chat/b')
  })
})
