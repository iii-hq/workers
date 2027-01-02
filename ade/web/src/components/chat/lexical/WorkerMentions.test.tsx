// @vitest-environment jsdom

import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $getSelection,
  type LexicalEditor,
} from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Markdown } from '@/lib/markdown'
import {
  iiiMentionRuntime,
  type MentionRuntime,
  setMentionRuntime,
} from '@/lib/mentions/runtime'
import type { MentionProvider } from '@/lib/mentions/types'
import { LexicalShell } from '../LexicalShell'
import { $exportComposerMarkdown } from './composer-markdown'

vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  // The / palette fetches skills when it opens; keep that fetch pending.
  getIiiClient: () => new Promise(() => {}),
}))

const kanban: MentionProvider = {
  v: 1,
  name: 'kanban',
  label: 'Tickets',
  icon: 'ticket',
  color: 'blue',
  search: 'kanban::mention::search',
  getFunctionId: 'kanban::mention::get',
}

const TICKET = '6ac4f6df-ec84-83e9-b480-4b54b9931ce0'

let container: HTMLDivElement
let root: Root
let runtime: MentionRuntime & {
  search: ReturnType<typeof vi.fn>
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  if (!('getBoundingClientRect' in Range.prototype)) {
    Object.defineProperty(Range.prototype, 'getBoundingClientRect', {
      configurable: true,
      value: () => ({
        top: 0,
        left: 0,
        right: 0,
        bottom: 0,
        width: 0,
        height: 0,
        x: 0,
        y: 0,
      }),
    })
  }
  if (!('ResizeObserver' in globalThis)) {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    )
  }
  runtime = {
    listProviders: vi.fn(async () => [kanban]),
    search: vi.fn(
      async (_provider: MentionProvider, { query }: { query: string }) =>
        query === 'nothing'
          ? []
          : [{ id: TICKET, label: 'Fix login redirect', hint: 'KAN-12' }],
    ),
    get: vi.fn(async () => ({
      id: TICKET,
      label: 'Fix login redirect',
      hint: 'KAN-12',
    })),
  }
  setMentionRuntime(runtime)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  setMentionRuntime(iiiMentionRuntime)
  vi.unstubAllGlobals()
})

async function wait(ms: number) {
  await act(async () => {
    await new Promise<void>((resolve) => setTimeout(resolve, ms))
  })
}

async function renderComposer(text: string) {
  const onSubmit = vi.fn()
  let editor!: LexicalEditor
  await act(async () => {
    root.render(
      <LexicalShell
        clearToken={0}
        onChange={() => {}}
        onSubmit={onSubmit}
        initialContent={(instance) => {
          editor = instance
          const paragraph = $createParagraphNode()
          paragraph.append($createTextNode(text))
          $getRoot().append(paragraph)
        }}
      />,
    )
  })
  await act(async () => {
    editor.update(() => $getRoot().selectEnd(), { discrete: true })
    await new Promise<void>((resolve) => setTimeout(resolve, 0))
  })
  const editable = container.querySelector<HTMLElement>(
    '[aria-label="message composer"]',
  )
  if (!editable) throw new Error('Composer not mounted')
  // Providers load, the menu opens, a debounced search lands.
  await wait(250)
  return { editor, editable, onSubmit }
}

/** Key by key, as a person types. */
async function type(editor: LexicalEditor, text: string) {
  for (const char of text) {
    await act(async () => {
      editor.update(() => $getSelection()?.insertText(char), {
        discrete: true,
      })
    })
  }
}

type Key = 'Tab' | 'Enter' | 'Escape'

function strike(editable: HTMLElement, key: Key) {
  const event = new KeyboardEvent('keydown', {
    key,
    code: key,
    keyCode: { Tab: 9, Enter: 13, Escape: 27 }[key],
    bubbles: true,
    cancelable: true,
  })
  editable.dispatchEvent(event)
  return event
}

async function press(editable: HTMLElement, key: Key) {
  const event = await act(async () => strike(editable, key))
  await wait(250)
  return event
}

function markdown(editor: LexicalEditor): string {
  return editor.getEditorState().read(() => $exportComposerMarkdown())
}

/** Every option on screen (Lexical also leaves an empty anchor listbox). */
function menuText(): string {
  return [...document.querySelectorAll('[role="option"]')]
    .map((option) => option.textContent)
    .join('\n')
}

describe('worker mentions in the composer', () => {
  it('offers the provider for @kan and drills into its search on Tab', async () => {
    const { editor, editable } = await renderComposer('@kan')
    expect(menuText()).toContain('@kanban')

    await press(editable, 'Tab')
    expect(markdown(editor)).toBe('@kanban:')
    expect(runtime.search).toHaveBeenCalledWith(
      kanban,
      expect.objectContaining({ query: '' }),
    )
    expect(menuText()).toContain('Fix login redirect')

    await press(editable, 'Enter')
    expect(markdown(editor)).toBe(`@kanban(id="${TICKET}") `)
    const pill = container.querySelector('[data-worker-mention="kanban"]')
    expect(pill?.getAttribute('data-mention-id')).toBe(TICKET)
    expect(pill?.textContent).toContain('Fix login redirect')
  })

  it('groups provider results under @text and inserts a picked item', async () => {
    const { editor, editable } = await renderComposer('see @fix')
    const headers = [...document.querySelectorAll('[role="presentation"]')].map(
      (header) => header.textContent,
    )
    expect(headers).toContain('Tickets')
    expect(menuText()).toContain('KAN-12')
    await press(editable, 'Enter')
    expect(markdown(editor)).toBe(`see @kanban(id="${TICKET}") `)
  })

  it('does not send a half-typed scoped search on Enter', async () => {
    const { editor, editable, onSubmit } =
      await renderComposer('@kanban:nothing')
    await press(editable, 'Enter')
    expect(onSubmit).not.toHaveBeenCalled()
    expect(markdown(editor)).toBe('@kanban:nothing')
  })

  it('finds an item by its whole name and replaces all of it', async () => {
    const { editor, editable, onSubmit } = await renderComposer('see @fix')
    await type(editor, ' login re')
    await wait(250)
    expect(menuText()).toContain('Fix login redirect')
    await press(editable, 'Enter')
    expect(onSubmit).not.toHaveBeenCalled()
    expect(markdown(editor)).toBe(`see @kanban(id="${TICKET}") `)
  })

  // Prevents: "see @" stays in front of the item when Enter comes right behind
  // the last letter, before the menu was told of it.
  it('replaces all of a name with spaces when Enter comes at once', async () => {
    const { editor, editable } = await renderComposer('see @fix')
    await type(editor, ' log')
    await wait(250)
    await act(async () => {
      const more = () => $getSelection()?.insertText('in')
      editor.update(more, { discrete: true })
      strike(editable, 'Enter')
    })
    await wait(250)
    expect(markdown(editor)).toBe(`see @kanban(id="${TICKET}") `)
  })

  it('sends a sentence that only starts like a name', async () => {
    const { editor, editable, onSubmit } = await renderComposer('@fix')
    await type(editor, ' the tests')
    expect(menuText()).toBe('')
    await press(editable, 'Enter')
    expect(onSubmit).toHaveBeenCalledTimes(1)
    expect(markdown(editor)).toBe('@fix the tests')
  })

  it('ends the search at the space when nobody has that name', async () => {
    runtime.search.mockImplementation(async () => [])
    const { editor, editable, onSubmit } = await renderComposer('@anna')
    await type(editor, ' can you look')
    await wait(250)
    expect(runtime.search.mock.calls.map(([, { query }]) => query)).toEqual([
      'anna',
    ])
    await press(editable, 'Enter')
    expect(onSubmit).toHaveBeenCalledTimes(1)
  })

  it('offers nothing when the answer comes back empty after the last key', async () => {
    let answer!: (found: never[]) => void
    runtime.search.mockImplementation(
      () => new Promise<never[]>((resolve) => (answer = resolve)),
    )
    const { editor, editable, onSubmit } = await renderComposer('@zoltan')
    await type(editor, ' can you look')
    await act(async () => answer([]))
    await wait(250)
    expect(menuText()).toBe('')
    await press(editable, 'Enter')
    expect(onSubmit).toHaveBeenCalledTimes(1)
    expect(markdown(editor)).toBe('@zoltan can you look')
  })

  it.each([
    [' login', true],
    [' the tests', false],
  ])('holds a slow answer against "@fix%s"', async (rest, fits) => {
    const items = [{ id: TICKET, label: 'Fix login redirect' }]
    let answer!: (found: typeof items) => void
    runtime.search.mockImplementation(
      (_provider: MentionProvider, { query }: { query: string }) =>
        query === 'fix'
          ? new Promise<typeof items>((resolve) => {
              answer = resolve
            })
          : Promise.resolve(items),
    )
    const { editor, editable, onSubmit } = await renderComposer('@fix')
    await type(editor, rest)
    expect(menuText()).toBe('')
    await act(async () => answer(items))
    await wait(250)
    expect(menuText().includes('Fix login redirect')).toBe(fits)
    await press(editable, 'Enter')
    expect(onSubmit).toHaveBeenCalledTimes(fits ? 0 : 1)
  })

  it('stays closed past a space after Escape', async () => {
    const { editor, editable, onSubmit } = await renderComposer('@fix')
    await type(editor, ' ')
    expect(menuText()).toContain('Fix login redirect')
    await press(editable, 'Escape')
    await type(editor, 'login')
    await wait(250)
    expect(menuText()).toBe('')
    await press(editable, 'Enter')
    expect(onSubmit).toHaveBeenCalledTimes(1)
  })

  it('turns a pasted token into the pill', async () => {
    const { editor } = await renderComposer(`ping @kanban(id="${TICKET}") now`)
    expect(markdown(editor)).toBe(`ping @kanban(id="${TICKET}") now`)
    expect(
      container.querySelector('[data-worker-mention="kanban"]'),
    ).not.toBeNull()
  })
})

describe('worker mentions in rendered messages', () => {
  it('renders the token as a pill and leaves code alone', () => {
    const html = renderToStaticMarkup(
      <Markdown>{`see @kanban(id="${TICKET}") and \`@kanban(id="x")\``}</Markdown>,
    )
    expect(html).toContain(`data-mention-id="${TICKET}"`)
    expect(html).toContain('<code')
    expect(html).toContain('@kanban(id=&quot;x&quot;)')
    expect(html.match(/data-worker-mention=/g)).toHaveLength(1)
  })

  it('still renders a reply whose model dropped the closing quote', () => {
    const html = renderToStaticMarkup(
      <Markdown>{`In @session(id="console-9db3a777), titled "hello":`}</Markdown>,
    )
    expect(html).toContain('data-mention-id="console-9db3a777"')
    // The `)` belongs to the token: nothing of it is left in the prose.
    expect(html).toContain('</span>, titled')
  })
})
