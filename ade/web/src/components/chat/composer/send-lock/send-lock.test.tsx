// @vitest-environment jsdom
import { $getRoot, type LexicalEditor } from 'lexical'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { insertIntoComposer } from '@/lib/composer-insert'
import { saveSendKey } from '@/lib/send-key'
import { Composer } from '../../Composer'
import { RichComposerFromProps } from '../tiptap/like-classic/props.fixture'
import { LONG_PRESS_MS, SHIFT_PREVIEW_DELAY_MS } from './SendLockLatch'
import {
  isSendLocked,
  subscribeSendLocks,
  toggleSendLock,
} from './send-lock-store'

vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<object>()),
  getIiiClient: async () => ({}),
}))

let root: Root
const onSubmit = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches: false,
    media,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  const nowhere = new DOMRect()
  for (const prototype of [Range.prototype, Element.prototype]) {
    Object.assign(prototype, {
      getClientRects: () => [nowhere],
      getBoundingClientRect: () => nowhere,
    })
  }
  Object.assign(document, { elementFromPoint: () => null })
  localStorage.clear()
  for (const chat of ['chat', 'other']) {
    if (isSendLocked(chat)) toggleSendLock(chat)
  }
  vi.clearAllMocks()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const field = () =>
  document.querySelector<HTMLElement>('[contenteditable="true"]')!
/** The old composer has no caret in jsdom until one is set. */
const placeCaret = () =>
  act(async () => {
    const { __lexicalEditor } = field() as HTMLElement & {
      __lexicalEditor?: LexicalEditor
    }
    __lexicalEditor?.update(() => void $getRoot().selectEnd(), {
      discrete: true,
    })
  })
const shackle = () =>
  document.querySelector<HTMLElement>('[aria-label="Lock sending"]')!
const button = (label: string) =>
  document.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)
const latch = () =>
  document.querySelector<HTMLElement>('[data-send-lock]')?.dataset.sendLock
const key = (
  name: string,
  init: KeyboardEventInit = {},
  type: 'keydown' | 'keyup' = 'keydown',
) =>
  act(async () => {
    field().dispatchEvent(
      new KeyboardEvent(type, {
        key: name,
        keyCode: name === 'Enter' ? 13 : 0,
        bubbles: true,
        cancelable: true,
        ...init,
      }),
    )
  })

describe.each([
  ['classic', Composer],
  ['rich', RichComposerFromProps],
] as const)('the send lock, %s composer', (_name, Shown) => {
  type Props = ComponentProps<typeof Composer>
  const render = (props: Partial<Props> = {}) =>
    act(async () =>
      root.render(
        <TooltipProvider>
          <Shown
            model="made-up::model"
            modelOptions={[]}
            permissionMode="manual"
            thinkingLevel="default"
            onModelChange={vi.fn()}
            onThinkingLevelChange={vi.fn()}
            onPermissionModeChange={vi.fn()}
            onSubmit={onSubmit}
            sessionId="chat"
            composerId="composer"
            initialText="a long text"
            {...props}
          />
        </TooltipProvider>,
      ),
    )
  const lines = () => field().querySelectorAll('p, br').length

  it('closed by a click: Enter adds a line, nothing sends, until it opens', async () => {
    await render()
    expect(latch()).toBe('open')
    await act(async () => shackle().click())
    expect(shackle().getAttribute('aria-pressed')).toBe('true')
    expect(latch()).toBe('closed')

    await placeCaret()
    const before = lines()
    await key('Enter')
    expect(lines()).toBeGreaterThan(before)
    await key('Enter', { metaKey: true })
    await key('Enter', { ctrlKey: true })
    const send = document.querySelector<HTMLButtonElement>(
      '[aria-label="sending is locked"]',
    )
    expect(send?.disabled).toBe(true)
    expect(onSubmit).not.toHaveBeenCalled()

    await act(async () => shackle().click())
    await key('Enter')
    expect(onSubmit).toHaveBeenCalledOnce()
  })

  it('stays closed after a new mount, and only for its own chat', async () => {
    await render()
    await act(async () => shackle().click())
    await act(async () => root.unmount())
    root = createRoot(document.body.appendChild(document.createElement('div')))
    await render()
    expect(latch()).toBe('closed')
    await act(async () => root.unmount())
    root = createRoot(document.body.appendChild(document.createElement('div')))
    await render({ sessionId: 'other' })
    expect(latch()).toBe('open')
  })

  it('Shift alone closes it for as long as it is held', async () => {
    vi.useFakeTimers()
    await render()
    await key('Shift', { shiftKey: true })
    expect(latch()).toBe('open')
    await act(async () => vi.advanceTimersByTime(SHIFT_PREVIEW_DELAY_MS))
    expect(latch()).toBe('closed')
    // Only shown: it is not pressed, and nothing is kept.
    expect(shackle().getAttribute('aria-pressed')).toBe('false')
    expect(isSendLocked('chat')).toBe(false)
    await key('Shift', {}, 'keyup')
    expect(latch()).toBe('open')
  })

  it('a capital does not move it', async () => {
    vi.useFakeTimers()
    await render()
    await key('Shift', { shiftKey: true })
    await key('A', { shiftKey: true })
    await act(async () => vi.advanceTimersByTime(SHIFT_PREVIEW_DELAY_MS * 3))
    expect(latch()).toBe('open')
  })

  it('closed by hand, it stays closed when Shift is let go', async () => {
    vi.useFakeTimers()
    await render()
    await act(async () => shackle().click())
    await key('Shift', { shiftKey: true })
    await act(async () => vi.advanceTimersByTime(SHIFT_PREVIEW_DELAY_MS))
    await key('Shift', {}, 'keyup')
    expect(latch()).toBe('closed')
  })

  it('shows no preview where Shift+Enter is what sends', async () => {
    saveSendKey('shift-enter')
    vi.useFakeTimers()
    await render()
    await key('Shift', { shiftKey: true })
    await act(async () => vi.advanceTimersByTime(SHIFT_PREVIEW_DELAY_MS))
    expect(latch()).toBe('open')
    await act(async () => shackle().click())
    await key('Enter', { shiftKey: true })
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('takes back a send that waited when it is closed', async () => {
    const loading = { submitBlocked: true, holdSubmit: true }
    await render(loading)
    await key('Enter')
    await act(async () => shackle().click())
    // Opened again before the chat can send: it stays taken back.
    await act(async () => shackle().click())
    await render()
    expect(onSubmit).not.toHaveBeenCalled()
    expect(field().textContent).toContain('a long text')
  })

  it('takes back a send decided before the chat opened', async () => {
    // As `lib/composer-insert` hands it out: once.
    let decided: string | undefined = 'a long text'
    const claimDraftSend = () => {
      const text = decided
      decided = undefined
      return text
    }
    await render({ submitBlocked: true, claimDraftSend })
    await act(async () => shackle().click())
    await act(async () => shackle().click())
    await render({ claimDraftSend })
    expect(onSubmit).not.toHaveBeenCalled()
    expect(field().textContent).toContain('a long text')
  })

  it('an answer waits beside a locked empty box, and goes by itself', async () => {
    toggleSendLock('chat')
    const heldSends = { current: [] }
    const loading = { initialText: '', heldSends, holdSubmit: true }
    await render({ ...loading, submitBlocked: true })
    await act(async () =>
      insertIntoComposer('Yes, do it', {
        submit: true,
        composerId: 'composer',
      }),
    )
    expect(field().textContent).toBe('')
    await render(loading)
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: 'Yes, do it',
      attachments: [],
    })
  })

  it('an answer that waits in the box goes out though the lock closes', async () => {
    const heldSends = { current: [] }
    const loading = { initialText: '', heldSends, holdSubmit: true }
    await render({ ...loading, submitBlocked: true })
    await act(async () =>
      insertIntoComposer('Yes, do it', {
        submit: true,
        composerId: 'composer',
      }),
    )
    expect(field().textContent).toBe('Yes, do it')
    await act(async () => shackle().click())
    expect(field().textContent).toBe('')
    await render(loading)
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: 'Yes, do it',
      attachments: [],
    })
  })

  it('an answer from another surface goes out all the same', async () => {
    await render()
    await act(async () => shackle().click())
    await act(async () =>
      insertIntoComposer('Yes, do it', {
        submit: true,
        composerId: 'composer',
      }),
    )
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text: 'Yes, do it',
      attachments: [],
    })
    expect(field().textContent).toContain('a long text')
  })

  it('a finger resting on the send button locks and unlocks, and never sends', async () => {
    vi.useFakeTimers()
    await render()
    const target = () =>
      document.querySelector<HTMLElement>(
        '[data-send-lock] > button:last-of-type',
      )!
    const finger = (type: string, x = 0) =>
      act(async () => {
        const event = new MouseEvent(type, { bubbles: true, clientX: x })
        Object.assign(event, { pointerType: 'touch' })
        Object.defineProperty(event, 'timeStamp', { value: Date.now() })
        target().dispatchEvent(event)
      })
    const rest = async (ms: number, moved = 0) => {
      await finger('pointerdown')
      await finger('pointermove', moved)
      await act(async () => vi.advanceTimersByTime(ms))
      await finger('pointerup')
      // A locked button is disabled: the browser tells nobody of the click.
      if ((target() as HTMLButtonElement).disabled) return
      // A finger's click counts as one; a key's or a screen reader's has none.
      await act(async () =>
        target().dispatchEvent(
          new MouseEvent('click', {
            bubbles: true,
            cancelable: true,
            detail: 1,
          }),
        ),
      )
    }
    await rest(LONG_PRESS_MS)
    expect(latch()).toBe('closed')
    await rest(LONG_PRESS_MS)
    expect(latch()).toBe('open')
    expect(onSubmit).not.toHaveBeenCalled()
    // The next click is a key's or a screen reader's.
    await rest(LONG_PRESS_MS)
    await act(async () => shackle().click())
    expect(latch()).toBe('open')
    // One that slid is no lock, but it was no tap either.
    await rest(LONG_PRESS_MS, 40)
    expect(latch()).toBe('open')
    expect(onSubmit).not.toHaveBeenCalled()
    await rest(LONG_PRESS_MS / 2, 40)
    expect(onSubmit).toHaveBeenCalledOnce()
  })

  it('stays in reach while a turn runs, for what is queued next', async () => {
    const running = { isStreaming: true, queueWhileStreaming: true }
    await render({ ...running, initialText: '' })
    expect(button('stop generating')).not.toBeNull()
    await key('l', { altKey: true, code: 'KeyL' })
    expect(isSendLocked('chat')).toBe(true)
    expect(latch()).toBe('closed')
    expect(button('stop generating')?.disabled).toBe(false)
  })

  it('keeps the focus on the button as Send becomes Stop', async () => {
    await render()
    const send = button('send message')
    await act(async () => send?.focus())
    await render({ isStreaming: true })
    expect(button('stop generating')).toBe(send)
    expect(document.activeElement).toBe(send)
  })

  it('the shortcut on the send button leaves the focus where it can unlock', async () => {
    await render()
    await act(async () => button('send message')?.focus())
    const press = () =>
      act(async () => {
        document.activeElement?.dispatchEvent(
          new KeyboardEvent('keydown', {
            key: 'l',
            code: 'KeyL',
            altKey: true,
            bubbles: true,
          }),
        )
      })
    await press()
    expect(document.activeElement).toBe(shackle())
    await press()
    expect(isSendLocked('chat')).toBe(false)
  })

  it('is heard when it turns, and only then', async () => {
    toggleSendLock('chat')
    await render()
    const heard = () =>
      document.querySelector('[data-send-lock] [role="status"]')?.textContent
    expect(heard()).toBe('')
    await key('l', { altKey: true, code: 'KeyL' })
    expect(heard()).toBe('Sending is unlocked.')
    await key('l', { altKey: true, code: 'KeyL' })
    expect(heard()).toContain('Sending is locked')
  })

  it('leaves the keys to an input method that is composing', async () => {
    await render()
    await key('l', { altKey: true, code: 'KeyL', isComposing: true })
    expect(isSendLocked('chat')).toBe(false)
  })

  it.each([false, true])(
    'the shortcut turns it once, phone width: %s',
    async (phone) => {
      // The old composer keeps a hidden second button mounted on a phone.
      vi.stubGlobal('matchMedia', (media: string) => ({
        matches: phone,
        media,
        addEventListener: () => {},
        removeEventListener: () => {},
      }))
      await render()
      // jsdom is no Mac.
      await key('l', { altKey: true, code: 'KeyL' })
      expect(isSendLocked('chat')).toBe(true)
      await key('l', { altKey: true, code: 'KeyL' })
      expect(isSendLocked('chat')).toBe(false)
    },
  )

  it('leaves Stop alone', async () => {
    toggleSendLock('chat')
    const onStop = vi.fn()
    await render({ isStreaming: true, initialText: '', onStop })
    await act(async () =>
      document
        .querySelector<HTMLElement>('[aria-label="stop generating"]')
        ?.click(),
    )
    expect(onStop).toHaveBeenCalledOnce()
  })
})

it('holds in this page when the browser stores nothing', async () => {
  const refused = vi
    .spyOn(Storage.prototype, 'setItem')
    .mockImplementation(() => {
      throw new DOMException('full', 'QuotaExceededError')
    })
  toggleSendLock('chat')
  toggleSendLock('other')
  // Every composer went away and one comes back, as in a switch of chats.
  subscribeSendLocks(() => {})()
  subscribeSendLocks(() => {})()
  expect([isSendLocked('chat'), isSendLocked('other')]).toEqual([true, true])
  refused.mockRestore()
})
