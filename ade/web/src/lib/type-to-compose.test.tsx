// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Composer } from '@/components/chat/Composer'
import { RichComposerFromProps } from '@/components/chat/composer/tiptap/like-classic/props.fixture'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { typeToCompose } from './type-to-compose'

let root: Root
let stop: () => void
let around: HTMLElement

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
  vi.stubGlobal('CSS', { escape: (value: string) => value })
  // jsdom has no layout: shown is what has no `hidden` around it.
  Object.assign(Element.prototype, {
    checkVisibility(this: Element) {
      return this.closest('[hidden]') === null
    },
  })
  const nowhere = new DOMRect()
  for (const prototype of [Range.prototype, Element.prototype]) {
    Object.assign(prototype, {
      getClientRects: () => [nowhere],
      getBoundingClientRect: () => nowhere,
    })
  }
  Object.assign(document, { elementFromPoint: () => null })
  document.body.innerHTML = '<main></main><div id="around"></div>'
  around = document.querySelector<HTMLElement>('#around') as HTMLElement
  root = createRoot(document.querySelector('main') as HTMLElement)
  stop = typeToCompose()
})
afterEach(async () => {
  stop()
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const composers = { classic: Composer, rich: RichComposerFromProps }
type Kind = keyof typeof composers
const composer = (kind: Kind, id: string, props = {}) => {
  const Shown = composers[kind]
  return (
    <Shown
      composerId={id}
      model="made-up::model"
      modelOptions={[]}
      permissionMode="manual"
      thinkingLevel="default"
      onModelChange={vi.fn()}
      onThinkingLevelChange={vi.fn()}
      onPermissionModeChange={vi.fn()}
      onSubmit={vi.fn()}
      {...props}
    />
  )
}
const render = (...shown: React.ReactNode[]) =>
  act(async () => root.render(<TooltipProvider>{...shown}</TooltipProvider>))
const press = (
  key: string,
  init: KeyboardEventInit = {},
  on: Element = document.body,
) =>
  act(async () => {
    on.dispatchEvent(
      new KeyboardEvent('keydown', {
        key,
        bubbles: true,
        cancelable: true,
        composed: true,
        ...init,
      }),
    )
  })
/** The composer that has the caret. */
const caret = () =>
  document.activeElement
    ?.closest('[data-composer-id]')
    ?.getAttribute('data-composer-id') ?? null
const put = (html: string) => {
  around.innerHTML = html
  return around.firstElementChild as HTMLElement
}

describe.each<Kind>(['classic', 'rich'])('%s', (kind) => {
  it('takes the caret to the end of the draft for a letter', async () => {
    await render(composer(kind, 'a', { initialText: 'one two' }))
    await press('h')
    expect(caret()).toBe('a')
    const selection = getSelection()
    const text = selection?.focusNode?.textContent ?? ''
    expect([text, selection?.focusOffset]).toEqual(['one two', 7])
  })

  it('takes in what is pasted nowhere', async () => {
    const onTextChange = vi.fn()
    await render(composer(kind, 'a', { onTextChange }))
    vi.stubGlobal(
      'ClipboardEvent',
      class extends Event {
        clipboardData: unknown
        constructor(type: string, init: ClipboardEventInit) {
          super(type, init)
          this.clipboardData = init.clipboardData
        }
      },
    )
    const event = new ClipboardEvent('paste', {
      bubbles: true,
      cancelable: true,
      clipboardData: {
        files: [],
        types: ['text/plain'],
        getData: (type: string) => (type === 'text/plain' ? 'pears' : ''),
      } as unknown as DataTransfer,
    })
    await act(async () => void document.body.dispatchEvent(event))
    expect(event.defaultPrevented).toBe(true)
    expect(caret()).toBe('a')
    expect(onTextChange.mock.lastCall?.[0]).toBe('pears')
  })

  it('leaves a chat alone that takes no text', async () => {
    await render(composer(kind, 'a', { blocked: true }))
    await press('h')
    expect(caret()).toBeNull()
  })
})

it('takes a character of the third level', async () => {
  await render(composer('rich', 'a'))
  await press('@', { ctrlKey: true, altKey: true, modifierAltGraph: true })
  expect(caret()).toBe('a')
})

it('goes to the one used last, of those on screen', async () => {
  const both = (hidden: boolean) =>
    render(
      <div key="a">{composer('rich', 'a')}</div>,
      <div key="b" hidden={hidden}>
        {composer('rich', 'b')}
      </div>,
    )
  await both(false)
  const field = document.querySelector<HTMLElement>(
    '[data-composer-id="b"] [contenteditable]',
  )
  await act(async () => field?.focus())
  await act(async () => field?.blur())
  await press('h')
  expect(caret()).toBe('b')
  await act(async () => field?.blur())
  await both(true)
  await press('h')
  expect(caret()).toBe('a')
})

describe('leaves the key where it is', () => {
  beforeEach(() => render(composer('rich', 'a')))

  it.each([
    ['a field', '<input>'],
    ['a row of a list', '<div role="option" tabindex="-1">Row</div>'],
    ['what takes keys of its own', '<div tabindex="0">Terminal</div>'],
    ['a card for a secret', '<div data-private-entry>Key</div>'],
    [
      "another pane's bare spot",
      '<div data-workspace-pane-id="ide" tabindex="-1">Editor</div>',
    ],
    ['a part that says it uses it', '<div aria-keyshortcuts="H J">Map</div>'],
  ])('%s', async (_, html) => {
    await press('h', {}, put(html))
    expect(caret()).toBeNull()
  })

  it('but not for a button or a link, which the click has left the focus on', async () => {
    for (const html of [
      '<button tabindex="0">Fold</button>',
      '<a href="#x">Link</a>',
      '<div role="button" tabindex="0">Chat</div>',
    ]) {
      const on = put(html)
      await act(async () => on.focus())
      await press('Enter', {}, on)
      expect(caret()).toBeNull()
      await press('h', {}, on)
      expect(caret()).toBe('a')
    }
  })

  it.each([
    ['a dialog', '<div role="dialog" data-open></div>'],
    ['a menu that closes', '<div role="menu" data-ending-style></div>'],
  ])('%s is open', async (_, html) => {
    put(html)
    await press('h')
    expect(caret()).toBeNull()
    put('<div role="dialog"></div>')
    await press('h')
    expect(caret()).toBe('a')
  })

  it('a shortcut, or a key the page has used, also one that came later', async () => {
    await press('c', { metaKey: true })
    await press('Escape')
    await press(' ')
    await press('f', { altKey: true })
    await press('h', { isComposing: true })
    const use = (event: Event) => event.preventDefault()
    window.addEventListener('keydown', use)
    await press('?')
    window.removeEventListener('keydown', use)
    expect(caret()).toBeNull()
  })

  it('what is typed after a click in another pane, until the chat is back', async () => {
    const other = put('<div data-workspace-pane-id="ide">Editor</div>')
    const click = (on: Element) =>
      on.dispatchEvent(new Event('pointerdown', { bubbles: true }))
    click(other)
    await press('h')
    expect(caret()).toBeNull()
    other.remove()
    await press('h')
    expect(caret()).toBe('a')
  })

  it.each([
    '<div data-private-entry><input></div>',
    '<div><input type="password"></div>',
    // A worker's card from before there was a way to say so.
    '<div data-iii-ui="older"><label>Key <input type="text"></label></div>',
    // One of its controls in the box itself.
    '<div data-composer-id="a"><div data-iii-ui="older"><input></div></div>',
    '<div data-composer-id="a"><input type="password"></div>',
  ])('what misses a field for a secret beside the chat: %s', async (html) => {
    const card = put(html)
    await press('h', {}, document.body)
    const pasted = new Event('paste', { bubbles: true, cancelable: true })
    const clipboardData = { getData: () => 'made-up-secret', files: [] }
    Object.assign(pasted, { clipboardData })
    await act(async () => void document.body.dispatchEvent(pasted))
    expect(caret()).toBeNull()
    expect(document.body.textContent).not.toContain('made-up-secret')
    // Answered, it is a line in the chat and asks for nothing.
    card.innerHTML = 'Saved'
    await press('h', {}, document.body)
    expect(caret()).toBe('a')
  })

  it("nothing for a worker's part without a field, nor for a chat inside one", async () => {
    put('<div data-iii-ui="older"><button>Run</button></div>')
    await press('h')
    expect(caret()).toBe('a')
    // A question's options: a drawn checkbox has a field inside.
    await act(async () => (document.activeElement as HTMLElement).blur())
    put(
      '<div data-iii-ui="harness"><input type="checkbox"><input aria-hidden="true"></div>',
    )
    await press('h')
    expect(caret()).toBe('a')
    await render(
      <div data-iii-ui="page" key="page">
        {composer('rich', 'b')}
      </div>,
    )
    await act(async () => (document.activeElement as HTMLElement).blur())
    await press('h')
    expect(caret()).toBe('b')
  })

  it("a question's digits, and only those", async () => {
    put('<div data-page-keys="1 2 3"></div>')
    await press('2')
    expect(caret()).toBeNull()
    await press('4')
    expect(caret()).toBe('a')
  })
})
