// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { type NextPrompt, useNextPrompt } from '@/hooks/use-next-prompt'
import { parseNextPromptSetting } from '@/lib/next-prompt'
import type { Message } from '@/types/chat'
import { Composer } from '../../Composer'
import { RichComposerFromProps } from '../tiptap/like-classic/props.fixture'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<object>()),
  getIiiClient: async () => ({ call }),
}))

let root: Root
let touch = false
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  touch = false
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches: touch && media === '(pointer: coarse)',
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
  call.mockReset()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

describe.each([
  ['classic', Composer],
  ['rich', RichComposerFromProps],
] as const)('the suggestion in the %s composer', (_name, Shown) => {
  const onSubmit = vi.fn()
  const dismiss = vi.fn()
  const field = () =>
    document.querySelector<HTMLElement>('[contenteditable="true"]')!
  const shown = () => document.querySelector('[data-next-prompt]')
  const render = (props: Partial<ComponentProps<typeof Composer>> = {}) =>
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
            suggestion={{ text: 'Now commit it.', dismiss }}
            {...props}
          />
        </TooltipProvider>,
      ),
    )
  const press = async (key: string, init: KeyboardEventInit = {}) => {
    const event = new KeyboardEvent('keydown', {
      key,
      bubbles: true,
      cancelable: true,
      ...init,
    })
    await act(async () => {
      field().dispatchEvent(event)
    })
    return event
  }
  beforeEach(() => vi.clearAllMocks())

  it.each(['Tab', 'ArrowRight'])('%s takes it as text', async (key) => {
    await render()
    expect(shown()?.textContent).toContain('Now commit it.')
    expect((await press(key)).defaultPrevented).toBe(true)
    expect(field().textContent).toBe('Now commit it.')
    expect(shown()).toBeNull()
    expect(onSubmit).not.toHaveBeenCalled()
  })

  /** As a touch keyboard writes: the keydown says nothing. */
  const type = async (data: string, init: InputEventInit = {}) => {
    const event = new InputEvent('beforeinput', {
      data,
      inputType: 'insertText',
      bubbles: true,
      cancelable: true,
      ...init,
    })
    await press('Unidentified', { keyCode: 229 } as KeyboardEventInit)
    await act(async () => {
      field().dispatchEvent(event)
    })
    return event
  }

  it.each([
    ['a space', ' '],
    ['a full-width space', '\u3000'],
  ])('%s takes it on a touch keyboard', async (_which, space) => {
    touch = true
    await render()
    expect((await type(space)).defaultPrevented).toBe(true)
    // Without the space, and still to be sent.
    expect(field().textContent).toBe('Now commit it.')
    expect(shown()).toBeNull()
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('a space of a keyboard at a touch screen is a space', async () => {
    touch = true
    await render()
    await press(' ', { code: 'Space' })
    await act(async () => {
      field().dispatchEvent(
        new InputEvent('beforeinput', {
          data: ' ',
          inputType: 'insertText',
          bubbles: true,
          cancelable: true,
        }),
      )
    })
    expect(field().textContent).not.toContain('Now commit it.')
  })

  it('a space stays a space with a mouse, in a word being composed, and without one', async () => {
    await render()
    await type(' ')
    expect(field().textContent).not.toContain('Now commit it.')
    touch = true
    await act(async () => root.unmount())
    root = createRoot(document.body.appendChild(document.createElement('div')))
    await render()
    await type(' ', { isComposing: true })
    expect(field().textContent).not.toContain('Now commit it.')
    await act(async () => root.unmount())
    root = createRoot(document.body.appendChild(document.createElement('div')))
    await render({ initialText: 'my own words' })
    await type(' ')
    expect(field().textContent).toContain('my own words')
    expect(field().textContent).not.toContain('Now commit it.')
  })

  it('a tap on its hint takes it, and leaves the caret', async () => {
    await render()
    const hint = document.querySelector<HTMLElement>('[data-use-suggestion]')
    const free = (type: string) =>
      hint?.dispatchEvent(
        new MouseEvent(type, { bubbles: true, cancelable: true }),
      )
    // WebKit sends no click for a tap whose pointerdown was stopped.
    expect(free('pointerdown')).toBe(true)
    expect(free('mousedown')).toBe(false)
    await act(async () => hint?.click())
    expect(field().textContent).toBe('Now commit it.')
  })

  it('Escape is rid of it', async () => {
    await render()
    await press('Escape')
    expect(dismiss).toHaveBeenCalledOnce()
    expect(field().textContent).toBe('')
  })

  it('keeps its room while it is typed over, and never takes any beside a draft', async () => {
    const room = () => document.querySelector('[data-suggestion-room]') !== null
    const suggestion = { text: 'Now commit it.', dismiss }
    await render({ suggestion: undefined })
    expect(room()).toBe(false)
    await render({ suggestion })
    expect(room()).toBe(true)
    await press('Tab')
    expect(shown()).toBeNull()
    expect(room()).toBe(true)
    // Sent, or put away: the box is back at one line.
    await render({ suggestion: undefined })
    expect(room()).toBe(false)
    // The next reply's comes while something is written.
    await render({ suggestion: { text: 'And push it.', dismiss } })
    expect(shown()).toBeNull()
    expect(room()).toBe(false)
  })

  it('leaves Tab alone without one, with Shift, and beside a draft', async () => {
    await render({ suggestion: undefined })
    expect((await press('Tab')).defaultPrevented).toBe(false)
    await render()
    expect((await press('Tab', { shiftKey: true })).defaultPrevented).toBe(
      false,
    )
    await act(async () => root.unmount())
    root = createRoot(document.body.appendChild(document.createElement('div')))
    await render({ initialText: 'my own words' })
    expect(shown()).toBeNull()
    await press('Tab')
    expect(field().textContent).toBe('my own words')
  })

  it('tells a screen reader what it is, and gives it a way to take it', async () => {
    await render()
    expect(field().getAttribute('aria-placeholder')).toBe(
      'Suggestion: Now commit it. Tab, on a touch keyboard a space, or the button after this field uses it.',
    )
    expect(field().getAttribute('aria-label')).toBe('message composer')
    // The hint is part of a drawing no screen reader sees; this one is not.
    const button = [...document.querySelectorAll('button')].find(
      (each) => each.textContent === 'Use suggested prompt',
    )
    expect(button?.closest('[aria-hidden="true"]')).toBeNull()
    // Behind the editor, and never in the way of the Tab key.
    expect(button?.tabIndex).toBe(-1)
    expect(
      field().compareDocumentPosition(button as Node) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy()
    await act(async () => button?.click())
    expect(field().textContent).toBe('Now commit it.')
    expect(document.body.textContent).not.toContain('Use suggested prompt')
  })
})

describe('when a chat asks for one', () => {
  let seen: NextPrompt | undefined
  let turn = 0
  function Chat(props: { messages: Message[]; offered: boolean }) {
    seen = useNextPrompt({ id: 'chat', ...props }, props.offered)
    return null
  }
  const reply = (over: object = {}): Message =>
    ({
      id: `reply-${turn}`,
      role: 'assistant',
      content: 'Done.',
      createdAt: Date.now(),
      ...over,
    }) as Message
  const show = (messages: Message[], offered = true) =>
    act(async () => root.render(<Chat messages={messages} offered={offered} />))
  beforeEach(() => {
    turn += 1
    call.mockResolvedValue({
      entry_id: `reply-${turn}`,
      suggestion: 'Commit it',
    })
  })

  it('once per reply, however often it is drawn', async () => {
    const messages = [reply()]
    await show(messages)
    expect(seen?.text).toBe('Commit it')
    await show([...messages])
    await show(messages, false)
    expect(seen).toBeUndefined()
    await show(messages)
    expect(seen?.text).toBe('Commit it')
    expect(call).toHaveBeenCalledExactlyOnceWith(
      'harness::next-prompt',
      { session_id: 'chat' },
      expect.anything(),
    )
  })

  it('never for a reply that runs, is old or is not the last word', async () => {
    await show([reply()], false)
    await show([reply({ streaming: true })])
    await show([reply({ content: ' ' })])
    await show([reply({ createdAt: Date.now() - 3_600_000 })])
    await show([reply(), { id: 'u', role: 'user', content: 'x' } as Message])
    expect(call).not.toHaveBeenCalled()
    expect(seen).toBeUndefined()
  })

  it('shows nothing on an error, and asks again another time', async () => {
    call.mockRejectedValueOnce(new Error('no such function'))
    const messages = [reply()]
    await show(messages)
    expect(seen).toBeUndefined()
    await show(messages, false)
    await show(messages)
    expect(seen?.text).toBe('Commit it')
  })

  it('asks again after "not now", and not after "no idea"', async () => {
    const messages = [reply()]
    call.mockResolvedValueOnce({ entry_id: null, suggestion: null })
    call.mockResolvedValueOnce({ entry_id: `reply-${turn}`, suggestion: null })
    for (const asked of [1, 2, 2]) {
      await show(messages)
      expect(call).toHaveBeenCalledTimes(asked)
      expect(seen).toBeUndefined()
      await show(messages, false)
    }
  })

  it('shows none that follows a reply the page does not have yet', async () => {
    const messages = [reply({ id: `reply-${turn}:1` })]
    call.mockResolvedValueOnce({ entry_id: 'later', suggestion: 'Push it' })
    await show(messages)
    expect(seen).toBeUndefined()
    await show(messages, false)
    await show(messages)
    expect(seen?.text).toBe('Commit it')
  })

  it('drops an answer that comes after the next message', async () => {
    let answer = (_: unknown) => {}
    call.mockReturnValueOnce(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    await show([reply()])
    await show([reply(), { id: 'u', role: 'user', content: 'x' } as Message])
    await act(async () => answer({ suggestion: 'Too late' }))
    expect(seen).toBeUndefined()
  })

  it('waits until somebody looks at the page', async () => {
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
    await show([reply()])
    expect(call).not.toHaveBeenCalled()
    hidden.mockReturnValue(false)
    await act(async () => document.dispatchEvent(new Event('visibilitychange')))
    expect(seen?.text).toBe('Commit it')
    hidden.mockRestore()
  })

  it('stays away once dismissed', async () => {
    const messages = [reply()]
    await show(messages)
    await act(async () => seen?.dismiss())
    expect(seen).toBeUndefined()
    await show([...messages])
    expect(seen).toBeUndefined()
  })

  it('knows a harness that has none', () => {
    expect(parseNextPromptSetting({ next_prompt: { enabled: true } })).toBe(
      true,
    )
    expect(parseNextPromptSetting({ next_prompt: { enabled: false } })).toBe(
      false,
    )
    expect(parseNextPromptSetting({})).toBeNull()
    expect(parseNextPromptSetting(null)).toBeNull()
  })
})
