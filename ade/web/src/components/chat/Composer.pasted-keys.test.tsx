// @vitest-environment jsdom
import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $isTextNode,
  type LexicalEditor,
} from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { KEPT_KEYS_EVENT, SECRET_CARD_EVENT } from '@/lib/pasted-keys/card'
import { KEPT_MS, keptReference } from '@/lib/pasted-keys/store'
import { Composer } from './Composer'

/** A key pasted into the draft, from the chip to the card that needs it. */

/** Made up, in the shape of the real thing. */
const NPM = `npm_${'aB3dEF5gH7jK9mN1pQ2rS4tU6vW8xY0zAbCd'}`
const OTHER = `npm_${'zZ9yEF5gH7jK9mN1pQ2rS4tU6vW8xY0zAbCd'}`

/** jsdom has neither. */
class FakeTransfer {
  private readonly data = new Map<string, string>()
  readonly files: File[] = []
  readonly items = { add: (file: File) => this.files.push(file) }
  get types() {
    return [...this.data.keys()]
  }
  setData(type: string, text: string) {
    this.data.set(type, text)
  }
  getData(type: string) {
    return this.data.get(type) ?? ''
  }
}
/** As in Firefox: the constructor takes no `clipboardData`. */
class FakeClipboardEvent extends Event {
  get clipboardData() {
    return new FakeTransfer()
  }
}

let chat = 0
let session = ''
let root: Root
let pane: HTMLElement
const onSubmit = vi.fn()
const onTextChange = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('DataTransfer', FakeTransfer)
  vi.stubGlobal('ClipboardEvent', FakeClipboardEvent)
  // jsdom measures nothing, and Lexical scrolls the caret into view.
  Range.prototype.getBoundingClientRect = () => new DOMRect()
  onSubmit.mockReset()
  onTextChange.mockReset()
  chat += 1
  session = `chat-${chat}`
  mountPane()
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

function mountPane() {
  pane = document.body.appendChild(document.createElement('section'))
  pane.setAttribute('data-chat-session-id', session)
  root = createRoot(pane.appendChild(document.createElement('div')))
}
const render = (props: Partial<React.ComponentProps<typeof Composer>> = {}) =>
  act(async () =>
    root.render(
      <Composer
        model="openai::gpt-6-astra"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={onSubmit}
        onTextChange={onTextChange}
        sessionId={session}
        keepsKeysOut
        {...props}
      />,
    ),
  )
const editor = () =>
  document.querySelector<HTMLElement>('[contenteditable="true"]') as HTMLElement
const strip = () => document.querySelector('[data-pasted-keys]')
const button = (name: string | RegExp) => {
  const found = [...document.querySelectorAll('button')].find((each) => {
    const label = each.getAttribute('aria-label') ?? each.textContent ?? ''
    return typeof name === 'string' ? label === name : name.test(label)
  })
  if (!found) throw new Error(`no button ${name}`)
  return found
}
const press = (name: string | RegExp) =>
  act(async () => {
    button(name).click()
    await Promise.resolve()
  })
const paste = (text: string) =>
  act(async () => {
    editor().focus()
    const data = new FakeTransfer()
    data.setData('text/plain', text)
    const event = new FakeClipboardEvent('paste', {
      bubbles: true,
      cancelable: true,
    })
    Object.defineProperty(event, 'clipboardData', { value: data })
    editor().dispatchEvent(event)
  })
/** Where a worker's part of the chat stands, as `ScopedExtension` draws it. */
function drawnBy(worker: string) {
  const scope = pane.appendChild(document.createElement('div'))
  scope.setAttribute('data-iii-ui', worker)
  return scope.appendChild(document.createElement('div'))
}
/** What a card in the pane is given for these fields. */
function cardGets(names: string[], sessionId = session, from = 'harness') {
  const fill = vi.fn()
  const detail = { sessionId, names, state: 'open', fill }
  act(() => {
    drawnBy(from).dispatchEvent(
      new CustomEvent(SECRET_CARD_EVENT, { detail, bubbles: true }),
    )
  })
  return fill.mock.calls[0]?.[0]
}
const cardSaved = (names: string[]) =>
  act(() => {
    const detail = { sessionId: session, names, state: 'saved' }
    drawnBy('harness').dispatchEvent(
      new CustomEvent(SECRET_CARD_EVENT, { detail, bubbles: true }),
    )
  })
const everSaid = () => JSON.stringify(onTextChange.mock.calls)

describe('a key pasted into the draft', () => {
  it('becomes a chip, and is in neither the draft nor the page', async () => {
    await render()
    await paste(NPM)
    expect(strip()?.textContent).toContain('NPM_TOKEN')
    expect(editor().textContent).toBe('')
    expect(document.body.innerHTML).not.toContain(NPM)
    expect(everSaid()).not.toContain(NPM)
  })

  it('leaves the other lines in the draft', async () => {
    await render()
    await paste(`for the release\n${NPM}`)
    expect(editor().textContent).toContain('for the release')
    expect(everSaid()).not.toContain(NPM)
    expect(strip()?.textContent).toContain('NPM_TOKEN')
  })

  it('is text where no agent could ask for it, and with ⌘⇧V', async () => {
    await render({ keepsKeysOut: false })
    await paste(NPM)
    expect(strip()).toBeNull()
    expect(editor().textContent).toBe(NPM)
    await render()
    await act(async () => {
      editor().dispatchEvent(
        new KeyboardEvent('keydown', {
          key: 'V',
          shiftKey: true,
          metaKey: true,
          bubbles: true,
        }),
      )
    })
    await paste(OTHER)
    expect(strip()).toBeNull()
    expect(editor().textContent).toContain(OTHER)
  })

  it('holds the send until it is decided, and says so', async () => {
    await render({ initialText: 'publish it' })
    await paste(NPM)
    expect(strip()?.querySelector('[role=alert]')).toBeNull()
    await press('send message')
    expect(onSubmit).not.toHaveBeenCalled()
    expect(strip()?.querySelector('[role=alert]')?.textContent).toMatch(/^Keep/)
    await press('Keep out of the chat')
    await press('send message')
    expect(onSubmit).toHaveBeenCalledOnce()
    const { text } = onSubmit.mock.calls[0][0]
    expect(text).toContain(`publish it ${keptReference('NPM_TOKEN')}`)
    expect(text).not.toContain(NPM)
  })

  // Prevents: a message that goes out by itself, or an edit, once the key
  // pasted after its Enter is removed.
  it('calls off an Enter that waits, also after the key is removed', async () => {
    const waits = { submitBlocked: true, holdSubmit: true }
    await render({ initialText: 'publish it', ...waits })
    await press('send message')
    button('waiting to send')
    await paste(NPM)
    button('send message')
    await press('NPM_TOKEN')
    await press('Remove')
    expect(strip()).toBeNull()
    await render({ initialText: 'publish it' })
    expect(onSubmit).not.toHaveBeenCalled()
    await press('send message')
    expect(onSubmit).toHaveBeenCalledOnce()
  })

  it('puts the name under a code block the draft ends with, not into it', async () => {
    await render({ initialText: '```\nnpm publish\n```' })
    await paste(NPM)
    await press('Keep out of the chat')
    await press('send message')
    const { text } = onSubmit.mock.calls[0][0]
    expect(text).toMatch(/npm publish\n```\s+NPM_TOKEN \(a secret/)
  })

  it('is still there after the composer was gone', async () => {
    await render()
    await paste(NPM)
    await act(async () => root.unmount())
    mountPane()
    await render()
    expect(strip()?.textContent).toContain('NPM_TOKEN')
  })

  it('goes into the draft only after a second yes', async () => {
    await render()
    await paste(NPM)
    await press('NPM_TOKEN')
    await press('Paste as is')
    expect(editor().textContent).toBe('')
    await press('Paste as is')
    expect(editor().textContent).toContain(NPM)
    expect(strip()).toBeNull()
  })

  it('asks which one is meant when two have the same name', async () => {
    await render()
    await paste(NPM)
    await paste(OTHER)
    expect(button(/^Keep all 2/).disabled).toBe(true)
    await act(async () => {
      ;[...document.querySelectorAll('[data-pasted-keys] button')]
        .filter((each) => each.textContent === 'NPM_TOKEN')
        .forEach((each, index) => {
          if (index === 1) (each as HTMLButtonElement).click()
        })
    })
    await press('Replace it')
    await press('Keep out of the chat')
    expect(cardGets(['NPM_TOKEN'])).toEqual({ NPM_TOKEN: OTHER })
  })
})

it('offers no keeping once the agent is one that cannot ask', async () => {
  await render()
  await paste(NPM)
  await render({ keepsKeysOut: false })
  expect(strip()?.textContent).toContain("This agent can't ask for a secret")
  expect(() => button('Keep out of the chat')).toThrow()
  await press('send message')
  expect(strip()?.textContent).toContain('Paste the key as it is or remove it')
})

it('waits with keeping while it is not known whether the agent can ask', async () => {
  await render()
  await paste(NPM)
  await render({ keepsKeysOut: null })
  expect(strip()?.textContent).not.toContain("can't ask")
  expect(button('Keep out of the chat').disabled).toBe(true)
})

it('keeps both names of one key', async () => {
  await render()
  await paste(`OPENAI_API_KEY=${NPM}\nEMBEDDINGS_KEY=${NPM}`)
  await press(/^Keep all 2/)
  expect(cardGets(['OPENAI_API_KEY', 'EMBEDDINGS_KEY'])).toEqual({
    OPENAI_API_KEY: NPM,
    EMBEDDINGS_KEY: NPM,
  })
})

it('knows a key it has: pasted twice, and pasted again after it was kept', async () => {
  await render()
  await paste(NPM)
  await paste(NPM)
  expect(strip()?.textContent).not.toContain('already called')
  await press('Keep out of the chat')
  await paste(NPM)
  expect(strip()?.textContent).not.toContain('already called')
  await press('Keep out of the chat')
  expect(strip()).toBeNull()
  await paste(OTHER)
  expect(strip()?.textContent).toContain('already called NPM_TOKEN')
})

describe('the card that asks for it', () => {
  const kept = async () => {
    await render()
    await paste(NPM)
    await press('Keep out of the chat')
  }

  it('gets the key by its name, in its own chat, until it was saved', async () => {
    await kept()
    expect(cardGets(['GITHUB_TOKEN'])).toBeUndefined()
    expect(cardGets(['NPM_TOKEN'], 'another-chat')).toBeUndefined()
    expect(cardGets(['OTP', 'NPM_TOKEN'])).toEqual({ NPM_TOKEN: NPM })
    expect(cardGets(['NPM_TOKEN'])).toEqual({ NPM_TOKEN: NPM })
    cardSaved(['NPM_TOKEN'])
    expect(cardGets(['NPM_TOKEN'])).toBeUndefined()
  })

  it('gets nothing while the key is only a chip, and is told once it is kept', async () => {
    await render()
    await paste(NPM)
    expect(cardGets(['NPM_TOKEN'])).toBeUndefined()
    const told = vi.fn()
    pane.addEventListener(KEPT_KEYS_EVENT, told)
    await press('Keep out of the chat')
    expect(told).toHaveBeenCalledOnce()
    expect(cardGets(['NPM_TOKEN'])).toEqual({ NPM_TOKEN: NPM })
  })

  it('is one the harness worker drew: nothing else gets the key', async () => {
    await kept()
    expect(cardGets(['NPM_TOKEN'], session, 'shell')).toBeUndefined()
    expect(cardGets(['NPM_TOKEN'])).toEqual({ NPM_TOKEN: NPM })
  })

  it('gets nothing after an hour', async () => {
    vi.useFakeTimers()
    await kept()
    act(() => vi.advanceTimersByTime(KEPT_MS - 1000))
    expect(cardGets(['NPM_TOKEN'])).toEqual({ NPM_TOKEN: NPM })
    act(() => vi.advanceTimersByTime(1000))
    expect(cardGets(['NPM_TOKEN'])).toBeUndefined()
  })
})

describe('"Add a secret" from the / menu', () => {
  /** Until `ready`, or for two seconds: what never comes is for the caller to say. */
  const until = async (ready: () => boolean) => {
    for (let left = 100; left > 0 && !ready(); left -= 1) {
      await act(async () => new Promise((done) => setTimeout(done, 20)))
    }
  }
  const offered = () =>
    [...document.querySelectorAll('[role=option]')].some((each) =>
      each.textContent?.includes('/secret'),
    )
  /** The draft with `/secr` typed into it, and Enter pressed on the menu. */
  async function pick(
    props: Parameters<typeof render>[0] = {},
    before = 'Publish it. /secr',
    after = '',
  ) {
    let lexical: LexicalEditor | undefined
    await render({
      initialContent: (instance) => {
        lexical = instance
        const p = $createParagraphNode()
        p.append($createTextNode(before + after))
        $getRoot().clear().append(p)
      },
      ...props,
    })
    // Only now: the menu hears what changes once it is there.
    await act(async () => {
      editor().focus()
      lexical?.update(
        () => {
          const words = $getRoot().getFirstDescendant()
          if ($isTextNode(words)) words.select(before.length, before.length)
        },
        { discrete: true },
      )
    })
    await until(offered)
    if (!offered()) return
    await act(async () => {
      const enter = { key: 'Enter', bubbles: true, cancelable: true }
      editor().dispatchEvent(new KeyboardEvent('keydown', enter))
    })
    await until(() => field('Value') !== null)
  }
  const field = (label: string) => {
    const id = [...document.querySelectorAll('label')].find(
      (each) => each.textContent === label,
    )?.htmlFor
    return document.getElementById(id ?? '') as HTMLInputElement
  }
  const type = (label: string, text: string) =>
    act(async () => {
      const proto = HTMLInputElement.prototype
      Object.getOwnPropertyDescriptor(proto, 'value')?.set?.call(
        field(label),
        text,
      )
      field(label).dispatchEvent(new Event('input', { bubbles: true }))
    })
  const SECRET = 'correct horse battery staple'

  beforeEach(() => {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    )
  })

  it('keeps a secret of any kind, and only its name goes into the message', async () => {
    await pick()
    expect(field('Value').type).toBe('password')
    expect(button('Add to message').disabled).toBe(true)
    await type('Value', SECRET)
    await type('Name', 'shop password')
    expect(button('Add to message').disabled).toBe(true)
    await type('Name', 'shop_password')
    expect(document.documentElement.outerHTML).not.toContain(SECRET)
    await press('Add to message')
    expect(field('Value')).toBeNull()
    expect(editor().textContent?.trim()).toBe(
      `Publish it. ${keptReference('SHOP_PASSWORD')}`,
    )
    expect(everSaid()).not.toContain(SECRET)
    expect(onSubmit).not.toHaveBeenCalled()
    expect(cardGets(['SHOP_PASSWORD'])).toEqual({ SHOP_PASSWORD: SECRET })
  })

  it('names a known kind of key by itself', async () => {
    await pick()
    await type('Value', `export DEPLOY_KEY=${NPM}`)
    expect(field('Name').value).toBe('DEPLOY_KEY')
    expect(document.body.textContent).toContain(
      'Only the value of “DEPLOY_KEY=…” is kept.',
    )
    await press('Add to message')
    expect(cardGets(['DEPLOY_KEY'])).toEqual({ DEPLOY_KEY: NPM })
  })

  it('takes no value of several lines, whose breaks the field would lose', async () => {
    await pick()
    for (const [kind, holder] of [
      ['paste', 'clipboardData'],
      ['drop', 'dataTransfer'],
    ]) {
      const event = new Event(kind, { bubbles: true, cancelable: true })
      const data = new FakeTransfer()
      data.setData('text/plain', 'first\nsecond\n')
      Object.defineProperty(event, holder, { value: data })
      await act(async () => void field('Value').dispatchEvent(event))
      expect(event.defaultPrevented).toBe(true)
      expect(document.querySelector('[role=alert]')?.textContent).toContain(
        'several lines',
      )
      await type('Value', kind)
      expect(document.querySelector('[role=alert]')).toBeNull()
    }
  })

  it('keeps only the value of a pasted NAME=value, says so, and all of it when asked', async () => {
    for (const whole of [false, true]) {
      await pick()
      await type('Value', 'DB_PASSWORD="hunter 2"')
      expect(field('Name').value).toBe('DB_PASSWORD')
      expect(document.body.textContent).toContain(
        'Only the value of “DB_PASSWORD=…” is kept.',
      )
      if (whole) {
        await press('Keep all of it')
        // Its start may be part of a password: it doesn't go into the message.
        expect(field('Name').value).toBe('')
        await type('Name', 'DB_PASSWORD')
      }
      await press('Add to message')
      expect(cardGets(['DB_PASSWORD'])).toEqual({
        DB_PASSWORD: whole ? 'DB_PASSWORD="hunter 2"' : 'hunter 2',
      })
      await act(async () => root.unmount())
      mountPane()
    }
    // Looks like one, and is none.
    await pick()
    await type('Value', 'QUJD==')
    expect(document.body.textContent).not.toContain('Only the value of')
  })

  it('asks again about the next text, and says when a comment is left out', async () => {
    await pick()
    await type('Value', 'A_KEY=x')
    await press('Keep all of it')
    expect(document.body.textContent).not.toContain('Only the value of')
    const paste = new Event('paste', { bubbles: true, cancelable: true })
    const data = new FakeTransfer()
    data.setData('text/plain', 'DB_PASSWORD=y #1')
    Object.defineProperty(paste, 'clipboardData', { value: data })
    await act(async () => void field('Value').dispatchEvent(paste))
    await type('Value', 'DB_PASSWORD=y #1')
    expect(document.body.textContent).toContain(
      'Only the value of “DB_PASSWORD=…” is kept, without the comment behind it.',
    )
    await press('Add to message')
    expect(cardGets(['DB_PASSWORD'])).toEqual({ DB_PASSWORD: 'y' })
  })

  it('takes a new value under a name it keeps, says so, and leaves the spaces at its ends', async () => {
    await pick()
    await type('Value', 'mistyped')
    await type('Name', 'SHOP_PASSWORD')
    expect(document.body.textContent).not.toContain('Takes the place')
    await press('Add to message')
    await act(async () => root.unmount())
    mountPane()
    await pick()
    await type('Value', ` ${SECRET} `)
    await type('Name', 'SHOP_PASSWORD')
    expect(document.body.textContent).toContain(
      'Takes the place of the SHOP_PASSWORD this chat has now.',
    )
    await press('Add to message')
    expect(cardGets(['SHOP_PASSWORD'])).toEqual({
      SHOP_PASSWORD: ` ${SECRET} `,
    })
  })

  it('takes no name a pasted key has that nobody decided on', async () => {
    await render()
    await paste(NPM)
    await act(async () => root.unmount())
    mountPane()
    await pick()
    await type('Value', SECRET)
    await type('Name', 'NPM_TOKEN')
    expect(document.body.textContent).toContain('Decide on it first.')
    expect(button('Add to message').disabled).toBe(true)
  })

  it('writes the name where the caret was', async () => {
    await pick({}, 'Log in with /secr', ' and publish.')
    await type('Value', SECRET)
    await type('Name', 'SHOP_PASSWORD')
    await press('Add to message')
    expect(editor().textContent).toBe(
      `Log in with ${keptReference('SHOP_PASSWORD')} and publish.`,
    )
  })

  it('leaves nothing in the field when it is closed without adding', async () => {
    await pick()
    await type('Value', SECRET)
    const input = field('Value')
    await press('Cancel')
    expect(field('Value')).toBeNull()
    expect(input.value).toBe('')
  })

  it('closes when the agent becomes one that cannot ask', async () => {
    await pick()
    expect(field('Value')).not.toBeNull()
    await render({ keepsKeysOut: false })
    expect(field('Value')).toBeNull()
    await render()
    expect(field('Value')).toBeNull()
  })

  it('is not offered where no agent could ask for it', async () => {
    await pick({ keepsKeysOut: false })
    expect(field('Value')).toBeNull()
    // Offered, it would have been picked, and its text gone.
    expect(editor().textContent).toBe('Publish it. /secr')
  })
})
