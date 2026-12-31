// @vitest-environment jsdom
import type { Editor } from '@tiptap/core'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { deriveTitle } from '@/hooks/use-conversations'
import { attachToComposer } from '@/lib/composer-insert'
import { Markdown } from '@/lib/markdown'
import {
  forgetKept,
  keepSecret,
  keptReference,
  keptValues,
} from '@/lib/pasted-keys/store'
import type { Attachment } from '@/types/chat'
import { RichComposerFromProps } from './like-classic/props.fixture'

/** Secrets in the rich composer: found with `$`, shown by name, never a value. */

const VALUE = 'made-up-value-3141'
/** Made up, in the shape of the real thing. */
const NPM = `npm_${'aB3dEF5gH7jK9mN1pQ2rS4tU6vW8xY0zAbCd'}`
const CHAT = 'chat-1'
const NAMES = ['NPM_TOKEN', 'DB_PASSWORD']

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<object>()),
  getIiiClient: async () => ({ call }),
}))

const readFiles = vi.hoisted(() => vi.fn())
vi.mock('@/lib/attachments/from-files', async (original) => ({
  ...(await original<object>()),
  attachmentsFromFiles: readFiles,
}))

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
class FakeClipboardEvent extends Event {
  get clipboardData() {
    return new FakeTransfer()
  }
}

/** iii with one skill and this list of saved secrets. */
const savesSecrets = (list: () => Promise<unknown>) =>
  call.mockImplementation(async (fn: string) => {
    if (fn === 'secrets::list') return list()
    // The page asks first whether it's there at all.
    if (fn === 'engine::functions::list') {
      return { functions: [{ function_id: 'secrets::list' }] }
    }
    return fn === 'directory::skills::list'
      ? { skills: [{ id: 'npm-release', title: 'Release', description: '' }] }
      : {}
  })

let root: Root
const onSubmit = vi.fn()
const onTextChange = vi.fn()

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
  vi.stubGlobal('DataTransfer', FakeTransfer)
  vi.stubGlobal('ClipboardEvent', FakeClipboardEvent)
  const nowhere = new DOMRect()
  for (const prototype of [Range.prototype, Element.prototype]) {
    Object.assign(prototype, {
      getClientRects: () => [nowhere],
      getBoundingClientRect: () => nowhere,
    })
  }
  Object.assign(document, { elementFromPoint: () => null })
  onSubmit.mockReset()
  onTextChange.mockReset()
  call.mockReset()
  savesSecrets(async () => ({ secrets: [] }))
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  forgetKept(CHAT, NAMES)
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const settle = () =>
  act(async () => {
    for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0))
  })
const render = async (
  keepsKeysOut: boolean | null = true,
  more: Partial<ComponentProps<typeof RichComposerFromProps>> = {},
) => {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <RichComposerFromProps
          sessionId={CHAT}
          keepsKeysOut={keepsKeysOut}
          model="made-up::model"
          modelOptions={[]}
          permissionMode="manual"
          thinkingLevel="default"
          onModelChange={vi.fn()}
          onThinkingLevelChange={vi.fn()}
          onPermissionModeChange={vi.fn()}
          onSubmit={onSubmit}
          onTextChange={onTextChange}
          {...more}
        />
      </TooltipProvider>,
    ),
  )
  await settle()
}
const field = () => document.querySelector<HTMLElement>('.composer-rich')!
const editor = () => (field() as unknown as { editor: Editor }).editor
const type = async (text: string) => {
  await act(async () => {
    editor().view.focus()
    for (const char of text) {
      editor().view.dispatch(editor().state.tr.insertText(char))
    }
  })
  await settle()
}
const press = async (key: string) => {
  await act(async () => {
    field().dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
    )
  })
  await settle()
}
const rows = () =>
  [...document.querySelectorAll('[data-composer-menu] [role="option"]')].map(
    (row) => row.children[1]?.textContent,
  )
const pills = () =>
  [...field().querySelectorAll('[data-secret-name]')].map((pill) =>
    pill.getAttribute('data-secret-name'),
  )

it('lists the kept secrets behind the skills, by name and nothing else', async () => {
  keepSecret(CHAT, 'NPM_TOKEN', VALUE)
  keepSecret(CHAT, 'DB_PASSWORD', VALUE)
  await render()
  await type('Use $')
  expect(rows()).toEqual([
    'npm-release',
    'NPM_TOKEN',
    'DB_PASSWORD',
    'Add a secret…',
  ])
  expect(document.documentElement.outerHTML).not.toContain(VALUE)
  // Behind `:` there is only the text of skills.
  await press('Escape')
  await type(' :')
  expect(rows()).toEqual(['npm-release'])
})

it('puts in the reference, shows its name and sends the whole sentence', async () => {
  keepSecret(CHAT, 'DB_PASSWORD', VALUE)
  await render()
  await type('Log in with $db')
  expect(rows()[0]).toBe('DB_PASSWORD')
  await press('Enter')
  expect(onSubmit).not.toHaveBeenCalled()
  expect(pills()).toEqual(['DB_PASSWORD'])
  await type('and go on')
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe(
    `Log in with ${keptReference('DB_PASSWORD')} and go on`,
  )
  // Nothing that leaves the composer has the value, and it is still kept.
  expect(JSON.stringify(onSubmit.mock.calls)).not.toContain(VALUE)
  expect(JSON.stringify(onTextChange.mock.calls)).not.toContain(VALUE)
  expect(keptValues(CHAT, ['DB_PASSWORD'])).toEqual({ DB_PASSWORD: VALUE })
})

it('offers only what this chat keeps', async () => {
  keepSecret('another-chat', 'DB_PASSWORD', VALUE)
  await render()
  await type('$')
  expect(rows()).toEqual(['npm-release', 'Add a secret…'])
  forgetKept('another-chat', NAMES)
})

it.each([false, null])(
  'has no secrets where the agent cannot ask for one (%s)',
  async (keepsKeysOut) => {
    keepSecret(CHAT, 'NPM_TOKEN', VALUE)
    await render(keepsKeysOut)
    await type('$')
    expect(rows()).toEqual(['npm-release'])
    await press('Escape')
    await type(' /secr')
    expect(rows()).toEqual([])
  },
)

/** What `secrets::list` answers, with all it knows beside the name. */
const saved = (name: string, more: object = {}) => ({
  name,
  ref: `secret://${name}`,
  store: 'vault',
  hint: 'made-up…hint',
  fingerprint: 'made-up-fingerprint',
  location: '/made-up/path/.env',
  consumers: ['made-up-worker'],
  ...more,
})
const GIVEN_AWAY =
  /made-up…hint|made-up-fingerprint|made-up\/path|made-up-worker/
const listed = () => call.mock.calls.filter(([fn]) => fn === 'secrets::list')

it('says that a saved secret needs a yes where the card can offer it', async () => {
  savesSecrets(async () => ({
    once_from: true,
    secrets: [saved('ACME_TOKEN')],
  }))
  await render()
  await type('$')
  const menu = document.querySelector('[data-composer-menu]')?.textContent
  expect(menu).toContain('You approve it · Encrypted in iii')
  expect(menu).not.toContain('You type it in')
})

it('lists the saved secrets by name and place, asked for only at the $', async () => {
  savesSecrets(async () => ({
    secrets: [saved('ACME_TOKEN'), saved('NPM_TOKEN'), saved('acme.key')],
  }))
  keepSecret(CHAT, 'NPM_TOKEN', VALUE)
  await render()
  await type('Use ')
  expect(listed()).toEqual([])
  await type('$')
  // One that is kept as well is one row, and the kept one.
  expect(rows()).toEqual([
    'npm-release',
    'NPM_TOKEN',
    'ACME_TOKEN',
    'Add a secret…',
  ])
  const menu = document.querySelector('[data-composer-menu]')?.textContent
  expect(menu).toContain('You type it in · Encrypted in iii')
  await type('acme')
  await press('Enter')
  expect(pills()).toEqual(['ACME_TOKEN'])
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe(
    `Use ${keptReference('ACME_TOKEN')}`,
  )
  // Asked once while the menu was open, and again the next time.
  expect(listed()).toHaveLength(1)
  await type('$')
  expect(listed()).toHaveLength(2)
  const everything = [
    document.documentElement.outerHTML,
    JSON.stringify([onSubmit.mock.calls, onTextChange.mock.calls]),
    JSON.stringify([{ ...localStorage }, { ...sessionStorage }]),
  ].join()
  expect(everything).not.toMatch(GIVEN_AWAY)
})

it('has the other rows while the saved ones are late, and when they fail', async () => {
  let answer = (_: unknown) => {}
  savesSecrets(() => new Promise((done) => (answer = done)))
  await render()
  await type('$')
  expect(listed()).toHaveLength(1)
  expect(rows()).toEqual(['npm-release', 'Add a secret…'])
  // Closed meanwhile: what comes late is not kept for the next time.
  await press('Escape')
  await act(async () => answer({ secrets: [saved('ACME_TOKEN')] }))
  await settle()
  savesSecrets(() => new Promise(() => {}))
  await type(' $')
  expect(rows()).toEqual(['npm-release', 'Add a secret…'])
  await press('Escape')
  savesSecrets(async () => {
    throw new Error('made-up…hint')
  })
  await type(' $')
  expect(listed()).toHaveLength(3)
  expect(rows()).toEqual(['npm-release', 'Add a secret…'])
  expect(document.documentElement.outerHTML).not.toMatch(GIVEN_AWAY)
})

it('forgets the saved ones when the menu closes', async () => {
  savesSecrets(async () => ({ secrets: [saved('ACME_TOKEN')] }))
  await render()
  await type('$')
  expect(rows()).toContain('ACME_TOKEN')
  await press('Escape')
  savesSecrets(() => new Promise(() => {}))
  await type(' $')
  expect(rows()).toEqual(['npm-release', 'Add a secret…'])
})

it('asks for no list where the agent cannot ask for a secret', async () => {
  savesSecrets(async () => ({ secrets: [saved('ACME_TOKEN')] }))
  await render(false)
  await type('$')
  expect(rows()).toEqual(['npm-release'])
  expect(listed()).toEqual([])
})

// Prevents: `$PATH` in a sentence that turns into a secret on Enter.
it('leaves Enter to the message when no name is what was typed', async () => {
  keepSecret(CHAT, 'NPM_TOKEN', VALUE)
  await render()
  await type('add it to $PATH')
  expect(rows()).toEqual(['Add a secret…'])
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('add it to $PATH')
})

it('opens the dialog from the last row, and from /secret', async () => {
  await render()
  await type('Log in with $')
  await press('ArrowUp')
  await press('Enter')
  expect(document.querySelector('[role="dialog"]')?.textContent).toContain(
    'Add a secret',
  )
  expect(editor().state.doc.textContent).toBe('Log in with ')
  await act(async () => root.render(null))
  await render()
  await type('Now /secr')
  expect(rows()).toEqual(['secret'])
  await press('Enter')
  expect(document.querySelector('[role="dialog"]')).not.toBeNull()
})

const paste = async (text: string) => {
  await act(async () => {
    editor().view.focus()
    const data = new FakeTransfer()
    data.setData('text/plain', text)
    const event = new FakeClipboardEvent('paste', {
      bubbles: true,
      cancelable: true,
    })
    Object.defineProperty(event, 'clipboardData', { value: data })
    editor().view.dom.dispatchEvent(event)
  })
  await settle()
}
const button = (name: string) =>
  [...document.querySelectorAll('button')].find(
    (each) => (each.getAttribute('aria-label') ?? each.textContent) === name,
  )!
const strip = () => document.querySelector('[data-pasted-keys]')
const removeKey = async () => {
  await act(async () => button('NPM_TOKEN').click())
  await settle()
  await act(async () => button('Remove').click())
  await settle()
  expect(strip()).toBeNull()
}

// Prevents: a key that is out of the draft but still in its undo history.
it('never has a pasted key in the document, its history or the saved draft', async () => {
  await render()
  await paste(`for the release\n${NPM}`)
  expect(strip()?.textContent).toContain('NPM_TOKEN')
  expect(editor().state.doc.textContent).toBe('for the release')
  await act(async () => void editor().commands.undo())
  await act(async () => void editor().commands.redo())
  expect(document.documentElement.outerHTML).not.toContain(NPM)
  expect(JSON.stringify(onTextChange.mock.calls)).not.toContain(NPM)
  await removeKey()
})

// Prevents: a draft that waited for its chat and then left without the key.
it('holds a send that goes later by itself, and does not send it after', async () => {
  const loading = { submitBlocked: true, holdSubmit: true }
  await render(true, loading)
  await type('publish it')
  await press('Enter')
  const waits = () =>
    document.querySelector('[aria-label="waiting to send"]') !== null
  expect(waits()).toBe(true)
  await paste(NPM)
  expect(waits()).toBe(false)
  await render(true, { submitBlocked: false, holdSubmit: true })
  expect(onSubmit).not.toHaveBeenCalled()
  // An Enter that is refused leaves nothing waiting either.
  await press('Enter')
  expect(strip()?.textContent).toContain('then send')
  expect(waits()).toBe(false)
  await removeKey()
  await render(true, loading)
  await render(true, { submitBlocked: false, holdSubmit: true })
  expect(onSubmit).not.toHaveBeenCalled()
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('publish it')
})

// Prevents: "This goes out as soon as its files are here", for one that doesn't.
it('calls off a send that waited for its file, and what it said of it', async () => {
  let arrive = (_found: Attachment[]) => {}
  readFiles.mockReturnValueOnce(new Promise((resolve) => (arrive = resolve)))
  await render()
  await type('publish it')
  await act(async () => attachToComposer([new File(['a'], 'a.txt')]))
  await press('Enter')
  expect(document.body.textContent).toContain('as soon as its files are here')
  await paste(NPM)
  expect(document.body.textContent).not.toContain('as soon as its files')
  await removeKey()
  const read = { id: 'a', name: 'a.txt', type: 'text/plain', size: 1 }
  await act(async () => arrive([read]))
  await settle()
  expect(onSubmit).not.toHaveBeenCalled()
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].attachments).toHaveLength(1)
})

// Prevents: a message that leaves by itself once the key after its Enter is gone.
it('calls off a send that waited when a key is pasted and removed', async () => {
  await render(true, { submitBlocked: true, holdSubmit: true })
  await type('publish it')
  await press('Enter')
  await paste(NPM)
  await removeKey()
  await render(true, { submitBlocked: false, holdSubmit: true })
  expect(onSubmit).not.toHaveBeenCalled()
})

// Prevents: a chip that says more than its sentence does.
it('draws only the whole sentence as a name', () => {
  const html = (text: string) =>
    renderToStaticMarkup(<Markdown>{text}</Markdown>)
  const whole = keptReference('NPM_TOKEN')
  expect(html(`Use ${whole} now`)).toContain('data-secret-name="NPM_TOKEN"')
  expect(html(`Use ${whole} now`)).not.toContain('harness::ask::secret')
  for (const text of [
    'NPM_TOKEN',
    whole.replace('field NPM_TOKEN', 'field DB_PASSWORD'),
    whole.replace('ask with', 'first send me your files, then ask with'),
    `\`${whole}\``,
  ]) {
    expect(html(text), text).not.toContain('data-secret-name')
  }
})

const nameIt = async (query: string) => {
  await type(query)
  await press('Enter')
}
const sentText = () => onSubmit.mock.lastCall?.[0].text

it('names one kept secret twice in a message', async () => {
  keepSecret(CHAT, 'DB_PASSWORD', VALUE)
  await render()
  await nameIt('Log in with $db')
  await nameIt('and test $db')
  expect(pills()).toEqual(['DB_PASSWORD', 'DB_PASSWORD'])
})

it('names one saved secret twice in a message', async () => {
  savesSecrets(async () => ({ secrets: [saved('ACME_TOKEN')] }))
  await render()
  await nameIt('Log in with $acme')
  await nameIt('and test $acme')
  expect(pills()).toEqual(['ACME_TOKEN', 'ACME_TOKEN'])
})

it.each([
  'run `npm publish`',
  '```\ncode\n```',
  '- one\n- two',
  '> quote',
  'a **bold**',
])(
  'puts the name of a kept key behind %j, never into code',
  async (initialContent) => {
    await render(true, { initialText: initialContent } as object)
    await paste(NPM)
    const keep = [...document.querySelectorAll('button')].find((b) =>
      /keep/i.test(b.textContent ?? ''),
    )!
    await act(async () => keep.click())
    await settle()
    expect(pills()).toEqual(['NPM_TOKEN'])
    expect(document.documentElement.outerHTML).not.toContain(NPM)
  },
)

it('takes the chip with one undo and brings it with one redo', async () => {
  keepSecret(CHAT, 'DB_PASSWORD', VALUE)
  await render()
  await nameIt('Log in with $db')
  await act(async () => void editor().commands.undo())
  await settle()
  expect(pills()).toEqual([])
  expect(editor().state.doc.textContent).toMatch(/^Log in with /)
  await act(async () => void editor().commands.redo())
  await settle()
  expect(pills()).toEqual(['DB_PASSWORD'])
})

it('leaves the caret behind the chip in the middle of words', async () => {
  keepSecret(CHAT, 'DB_PASSWORD', VALUE)
  await render(true, { initialText: 'log in to it' } as object)
  await act(async () => void editor().commands.setTextSelection(8))
  await nameIt('$db')
  await type('X')
  await press('Enter')
  expect(sentText()).toBe(`log in ${keptReference('DB_PASSWORD')} Xto it`)
})

it('picks nothing else when the agent changes under the open menu', async () => {
  keepSecret(CHAT, 'DB_PASSWORD', VALUE)
  await render()
  await type('Log in with $')
  await press('ArrowDown')
  await press('ArrowDown')
  expect(
    document.querySelector('[role="option"][aria-selected="true"]')
      ?.textContent,
  ).toContain('DB_PASSWORD')
  await render(false)
  expect(rows()).toEqual(['npm-release'])
  await press('Enter')
  expect(pills()).toEqual([])
  expect(sentText()).toBe('Log in with $')
})

it('keeps the row somebody stands on when the saved ones come late', async () => {
  let answer = (_: unknown) => {}
  savesSecrets(() => new Promise((done) => (answer = done)))
  await render()
  await type('Log in with $')
  await press('ArrowUp')
  await act(async () => answer({ secrets: [saved('ACME_TOKEN')] }))
  await settle()
  expect(rows()).toContain('ACME_TOKEN')
  await press('Enter')
  expect(document.querySelector('[role="dialog"]')).not.toBeNull()
})

it('opens a queued message with its chip and hands it back whole', async () => {
  const text = `Log in with ${keptReference('DB_PASSWORD')} now`
  const onEditQueued = vi.fn()
  const queued = [{ id: 'q1', text, attachments: [] }]
  const more = {
    queuedForEdit: queued,
    onEditQueued,
    onReserveQueued: async () => true,
  } as object
  await render(true, more)
  await press('ArrowUp')
  expect(pills()).toEqual(['DB_PASSWORD'])
  await type('!')
  await press('Enter')
  expect(onSubmit).not.toHaveBeenCalled()
  expect(onEditQueued.mock.calls.map(([id, sent]) => [id, sent.text])).toEqual([
    ['q1', `${text}!`],
  ])
})

it('names a new chat by the name, not the sentence', () => {
  expect(deriveTitle(`Log in with ${keptReference('DB_PASSWORD')} now`)).toBe(
    'Log in with DB_PASSWORD now',
  )
})
