// @vitest-environment jsdom
// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { Slice } from '@tiptap/pm/model'
import { NodeSelection, TextSelection } from '@tiptap/pm/state'
import { act, createRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { dropDiffHunkLines } from '@/lib/composer-editor/diff-hunk'
import { buildDocJson } from '@/lib/composer-editor/from-markdown'
import { flatToPm, markdownToFlat } from '@/lib/composer-editor/offsets'
import { openDraft } from '@/lib/composer-editor/opened-draft'
import { serializeEditorDoc } from '@/lib/composer-editor/to-markdown'
import type { Attachment } from '@/types/chat'
import { DraftEditor, type DraftEditorHandle } from './DraftEditor'
import { copiedDraft, markdownSelection } from './draft'
import { COMPOSER_SCHEMA } from './extensions'

const file = (id: string): Attachment => ({
  id,
  name: `${id}.txt`,
  type: 'text/plain',
  size: 1,
})

let root: Root
let host: HTMLDivElement
const onChange = vi.fn()
const submit = vi.fn()
const history = vi.fn(() => false)
const menu = vi.fn((_event: KeyboardEvent) => false)
const openFile = vi.fn()
const onCopy = vi.fn()
const ref = createRef<DraftEditorHandle>()

beforeEach(() => {
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  vi.clearAllMocks()
  // jsdom has no layout, so no place is under the mouse.
  Object.assign(document, { elementFromPoint: () => null })
  Object.assign(Range.prototype, {
    getClientRects: () => [],
    getBoundingClientRect: () => new DOMRect(),
  })
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

async function open(
  text = '',
  files: Attachment[] = [],
  disabled = false,
  autoFocus = false,
) {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <DraftEditor
          ref={ref}
          initialText={text}
          initialChips={files}
          placeholder="Send a message…"
          ariaLabel="message composer"
          disabled={disabled}
          autoFocus={autoFocus && !disabled}
          chips={{ attachments: files, openFile }}
          keys={{ sendKey: 'enter', submit, menu, history }}
          onChange={onChange}
          onPaste={() => false}
          onCopy={onCopy}
        />
      </TooltipProvider>,
    ),
  )
  return ref.current!
}
const saved = () => onChange.mock.lastCall?.[0]
const type = (text: string) =>
  act(async () => {
    const view = ref.current!.editor()!.view
    for (const char of text) {
      const { from, to } = view.state.selection
      const insert = () => view.state.tr.insertText(char, from, to)
      const taken = view.someProp('handleTextInput', (f) =>
        f(view, from, to, char, insert),
      )
      if (!taken) view.dispatch(insert())
    }
  })
const press = (key: string, init: KeyboardEventInit = {}) =>
  act(async () => {
    const view = ref.current!.editor()!.view
    const event = new KeyboardEvent('keydown', {
      key,
      cancelable: true,
      ...init,
    })
    view.someProp('handleKeyDown', (f) => f(view, event))
  })

it('opens a draft without reporting a change', async () => {
  const handle = await open('- one\ntwo', [file('a')])
  expect(onChange).not.toHaveBeenCalled()
  expect(handle.read().chips).toEqual([{ id: 'a', offset: 0 }])
  expect(host.querySelector('[data-attachment-node="a"]')).not.toBeNull()
})

it('reports typing as Markdown', async () => {
  await open()
  await type('- one')
  await press('Enter', { shiftKey: true })
  await type('two **bold** `x` ')
  expect(saved()).toBe('- one\n- two **bold** `x` ')
})

it('turns a finished token into its chip and keeps its text', async () => {
  await open()
  await type('see #file(src/a.ts:3-9) and /skill:review ')
  expect(saved()).toBe('see #file(src/a.ts:3-9) and /skill:review ')
  expect(host.querySelector('[data-file-path="src/a.ts:3-9"]')).not.toBeNull()
  expect(
    host.querySelector('[data-slash-command="/skill:review"]'),
  ).not.toBeNull()
})

// The document has to be the one the saved text opens as, or a reload changes it.
it.each([
  ['intro\n  - child', '- intro\n  - child'],
  ['intro\n  - child\n- next', '- intro\n  - child\n- next'],
  ['intro\n  1. child\n  2. two', '- intro\n  1. child\n  2. two'],
  ['intro\n- next', '- intro\n- next'],
])('makes %j an item with what is indented under it', async (before, after) => {
  await open(before)
  await act(async () => {
    ref.current?.editor()?.commands.setTextSelection(1)
  })
  await type('- ')
  const made = ref.current?.editor()?.getJSON()
  expect(saved()).toBe(after)
  await act(async () => root.unmount())
  root = createRoot(host)
  await open(after)
  expect(made).toEqual(ref.current?.editor()?.getJSON())
})

it('keeps a file through a paste with no words, in code, and by a fence', async () => {
  await open()
  await act(async () => ref.current?.insertText('', [{ id: 'a', offset: 0 }]))
  expect(ref.current?.read().chips.map((chip) => chip.id)).toEqual(['a'])
  await type('```js')
  await press('Enter', { shiftKey: true })
  expect(ref.current?.read().chips.map((chip) => chip.id)).toEqual(['a'])
  await act(async () => ref.current?.load('```\ncode\n```'))
  await act(async () => {
    ref.current?.editor()?.commands.setTextSelection(3)
  })
  await act(async () =>
    ref.current?.insertText('note', [{ id: 'b', offset: 0 }]),
  )
  const { text, chips } = ref.current!.read()
  expect(text).toContain('conoted')
  expect(chips.map((chip) => chip.id)).toEqual(['b'])
})

it('pastes a token into inline code as it is written', async () => {
  await open('see `ab` here')
  await act(async () => {
    ref.current?.editor()?.commands.setTextSelection(6)
  })
  await paste('#file(a.ts)')
  expect(saved()).toMatch(/`[^`]*#file\(a\.ts\)[^`]*`/)
  expect(saved()).not.toMatch(/ #file|\) b/)
  expect(host.querySelector('[data-file-path]')).toBeNull()
})

it('keeps code from left to right beside a line from right to left', async () => {
  await open('مرحبا\n\n```\ncode\n```')
  expect(host.querySelector('pre')?.getAttribute('dir')).toBe('ltr')
})

it('sends on Enter and breaks the line on Shift+Enter', async () => {
  await open('hello')
  await press('Enter')
  expect(submit).toHaveBeenCalledTimes(1)
  await press('Enter', { shiftKey: true })
  await type('there')
  expect(saved()).toBe('hello\nthere')
  expect(submit).toHaveBeenCalledTimes(1)
})

it('nests a list item with Tab and keeps the chips in place', async () => {
  const handle = await open('- one\n- two')
  await act(async () => handle.insertChips(['a'], 'caret'))
  await press('Tab')
  expect(saved()).toBe('- one\n  - two ')
  expect(handle.read().chips).toEqual([
    { id: 'a', offset: '- one\n  - two'.length },
  ])
  await press('Tab', { shiftKey: true })
  expect(saved()).toBe('- one\n- two ')
  expect(onChange.mock.lastCall?.[1]).toEqual(['a'])
})

it('reports a chip that is deleted and one that comes back', async () => {
  const handle = await open('hi ', [file('a')])
  const editor = handle.editor()!
  await act(async () => editor.commands.selectAll())
  await act(async () => editor.commands.deleteSelection())
  expect(onChange.mock.lastCall).toEqual(['', [], undefined, false])
  await act(async () => editor.commands.undo())
  expect(onChange.mock.lastCall?.[1]).toEqual(['a'])
})

it('reads inserted text as a draft, in one undo step', async () => {
  const handle = await open('before')
  await press('Enter', { shiftKey: true })
  await act(async () =>
    handle.insertText('1. one\n2. two\n```ts\nconst a = 1\n```'),
  )
  expect(saved()).toBe('before\n1. one\n2. two\n```ts\nconst a = 1\n```')
  await act(async () => handle.editor()!.commands.undo())
  expect(saved()).toBe('before\n')
})

it('loads another text without a report or an undo into the old one', async () => {
  const handle = await open('mine')
  await act(async () => handle.load('queued', [{ id: 'a' }]))
  expect(onChange).not.toHaveBeenCalled()
  expect(handle.editor()!.commands.undo()).toBe(false)
  expect(handle.read().text).toBe(' queued')
})

it('wraps selected words in the mark typed over them', async () => {
  const handle = await open('make this bold')
  await act(async () =>
    handle.editor()!.commands.setTextSelection({ from: 6, to: 10 }),
  )
  await type('`')
  expect(saved()).toBe('make `this` bold')
})

it('puts a chip back at its place, and in front when that is in code', async () => {
  const text = 'compare this\n```\ncode\n```\nwith that'
  const handle = await open(text, [
    { ...file('a'), offset: 'compare '.length },
    { ...file('b'), offset: text.indexOf('ode') },
    { ...file('c'), offset: text.length },
  ])
  const { text: sent, chips } = handle.read()
  expect(sent).toBe(` ${text}`)
  expect(chips).toEqual([
    { id: 'b', offset: 0 },
    { id: 'a', offset: ' compare '.length },
    { id: 'c', offset: sent.length },
  ])
  expect(onChange).not.toHaveBeenCalled()
})

const keydown = (init: KeyboardEventInit) => {
  const event = new KeyboardEvent('keydown', {
    bubbles: true,
    cancelable: true,
    ...init,
  })
  ref.current!.editor()!.view.dom.dispatchEvent(event)
  return event
}

it('leaves Escape to the chat unless a menu takes it', async () => {
  await open('hello')
  const seen = vi.fn()
  host.addEventListener('keydown', seen)
  expect(keydown({ key: 'Escape' }).defaultPrevented).toBe(false)
  expect(seen).toHaveBeenCalledTimes(1)
  menu.mockReturnValueOnce(true)
  expect(keydown({ key: 'Escape' }).defaultPrevented).toBe(true)
})

it('follows the direction of the line', async () => {
  await open('اكتب دالة تجمع الأرقام\nfix the test')
  const [first, second] = host.querySelectorAll('.composer-editor > p')
  expect(first.getAttribute('dir')).toBe('rtl')
  expect(second.getAttribute('dir')).toBe('ltr')
})

it('colours code by its language and names it', async () => {
  await open('```ts\nconst a = "x"\n```\n```\nconst b = 1\n```')
  const [typed, plain] = host.querySelectorAll('pre')
  expect(typed.getAttribute('data-language')).toBe('ts')
  const words = [...typed.querySelectorAll<HTMLElement>('[style]')]
  expect(words.map((word) => word.textContent)).toEqual(
    expect.arrayContaining(['const', '"x"']),
  )
  expect(typed.textContent).toBe('const a = "x"')
  expect(plain.querySelector('[style]')).toBeNull()
})

/** ProseMirror hands keys on later on phones and iPads, without modifiers. */
const replay = (key: string) =>
  act(async () => {
    const view = ref.current!.editor()!.view
    const event = Object.assign(new Event('keydown', { cancelable: true }), {
      key,
      code: key,
    }) as KeyboardEvent
    view.someProp('handleKeyDown', (f) => f(view, event))
  })

it('sends and breaks the line with a key handed on without modifiers', async () => {
  await open('hello')
  await act(async () => void keydown({ key: 'Enter' }))
  submit.mockClear()
  await replay('Enter')
  expect(submit).toHaveBeenCalledTimes(1)
  await act(async () => void keydown({ key: 'Enter', shiftKey: true }))
  await replay('Enter')
  expect(submit).toHaveBeenCalledTimes(1)
  expect(saved()).toBe('hello\n\n')
  await act(async () => void keydown({ key: 'Enter', altKey: true }))
  await replay('Enter')
  expect(submit).toHaveBeenCalledTimes(1)
})

it('opens chips at their places whatever order the files are in', async () => {
  const handle = await open('ab\ncd', [
    { ...file('late'), offset: 3 },
    { ...file('early'), offset: 0 },
  ])
  expect(handle.read()).toEqual({
    text: 'ab\ncd',
    chips: [
      { id: 'early', offset: 0 },
      { id: 'late', offset: 3 },
    ],
  })
})

it('keeps a chip before its word when nesting renumbers the list', async () => {
  const text = '1. one\n2. two x\n3. three y'
  const handle = await open(text, [
    { ...file('a'), offset: text.indexOf('x') },
    { ...file('b'), offset: text.indexOf('y') },
  ])
  const words = () => {
    const { text: now, chips } = handle.read()
    return chips.map(({ id, offset }) => [id, now.slice(offset)[0]])
  }
  await act(async () => {
    let at = 0
    handle.editor()!.state.doc.descendants((node, pos) => {
      if (node.text?.startsWith('two')) at = pos
    })
    handle.editor()!.commands.setTextSelection(at)
  })
  await press('Tab')
  expect(saved()).toBe('1. one\n   1. two x\n2. three y')
  expect(words()).toEqual([
    ['a', 'x'],
    ['b', 'y'],
  ])
  await press('Tab', { shiftKey: true })
  expect(saved()).toBe(text)
  expect(words()).toEqual([
    ['a', 'x'],
    ['b', 'y'],
  ])
})

/** A press and a click, as a browser sends them to what is under the mouse. */
const click = (target: Element, init: MouseEventInit = {}) =>
  act(async () => {
    for (const name of ['mousedown', 'mouseup', 'click']) {
      target.dispatchEvent(
        new MouseEvent(name, { bubbles: true, cancelable: true, ...init }),
      )
    }
  })

it('opens the file a token names, but not a folder', async () => {
  const handle = await open('#file(src/a.ts:3-9) #file(src/)')
  const { state } = handle.editor()!
  const chip = (path: string) =>
    host.querySelector(`[data-file-path="${path}"]`)!
  await click(chip('src/a.ts:3-9').firstElementChild!)
  expect(openFile).toHaveBeenCalledExactlyOnceWith({
    path: 'src/a.ts',
    range: { from: 3, to: 9 },
  })
  // Selected, the next letter would replace it.
  expect(handle.editor()!.state.selection.eq(state.selection)).toBe(true)
  await click(chip('src/a.ts:3-9'), { shiftKey: true })
  await click(chip('src/'))
  expect(openFile).toHaveBeenCalledTimes(1)
})

it('leaves the draft alone when a chip in it is only pressed', async () => {
  const seen = vi.fn()
  const handle = await open('', [file('a')])
  const { view } = handle.editor()!
  view.setProps({ handleDOMEvents: { mousedown: () => (seen(), true) } })
  await click(host.querySelector('[data-attachment-node="a"] button svg')!)
  expect(seen).not.toHaveBeenCalled()
})

it.each(['run `npm test` x', 'see **bold words** x', '- a\n- b `c d` e'])(
  'keeps %j as it is around a chip in its styled words',
  async (text) => {
    const offset = text.indexOf(' ', text.search(/[`*]/))
    const handle = await open(text, [{ ...file('a'), offset }])
    expect(handle.read().text).toBe(text)
    await press('Tab')
    await press('Tab', { shiftKey: true })
    expect(handle.read()).toEqual({ text, chips: [{ id: 'a', offset }] })
  },
)

it.each([
  ['- one two\n- three', 'two'],
  ['# a head line', 'line'],
  ['> quoted words', 'words'],
  ['- one\n\nafter it', 'it'],
])('copies %j with its chip where it is in the words', async (text, word) => {
  const offset = text.indexOf(word)
  const handle = await open(text, [{ ...file('a'), offset }])
  await act(async () => handle.editor()!.commands.selectAll())
  const data = new Map<string, string>()
  const event = Object.assign(new Event('copy', { cancelable: true }), {
    clipboardData: {
      setData: (type: string, value: string) => data.set(type, value),
    },
  })
  handle.editor()!.view.dom.dispatchEvent(event)
  const copied = data.get('text/plain')!
  const [chip] = onCopy.mock.lastCall![1]
  expect(copied).toBe(text)
  expect(copied.slice(chip.offset)).toMatch(new RegExp(`^${word}`))
})

// Prevents: a file that is gone without a word, since a letter takes the place
// of the chip that was pressed.
it.each([
  ['a letter', { key: 'p' }],
  ["a phone's keyboard", { key: 'Unidentified', keyCode: 229 }],
  ['a sign with AltGr', { key: '@', ctrlKey: true, altKey: true }],
])('writes behind a chip that was pressed, with %s', async (_, init) => {
  await open('check  now', [{ ...file('a'), offset: 6 }])
  const { view } = ref.current?.editor() ?? {}
  if (!view) throw Error('no editor')
  let at = -1
  view.state.doc.descendants((node, pos) => {
    if (node.attrs.id === 'a') at = pos
  })
  const press = (key: KeyboardEventInit) =>
    act(async () => {
      view.dispatch(
        view.state.tr.setSelection(NodeSelection.create(view.state.doc, at)),
      )
      view.dom.dispatchEvent(
        new KeyboardEvent('keydown', { ...key, bubbles: true }),
      )
    })
  await press(init)
  expect(view.state.selection).toBeInstanceOf(TextSelection)
  await type('please')
  expect(saved()).toBe('check please now')
  expect(onChange.mock.lastCall?.[1]).toEqual(['a'])
  // A key that takes it out still does.
  await press({ key: 'Shift' })
  expect(view.state.selection).toBeInstanceOf(NodeSelection)
})

// Prevents: a file, text or a new line in the place of that chip.
it.each<[string, string, string, (box: DraftEditorHandle) => unknown]>([
  [
    'a file',
    'check  now',
    'check   now',
    (box) => box.insertChips(['b'], 'caret'),
  ],
  [
    'text',
    'check  now',
    'check  please now',
    (box) => box.insertText(' please'),
  ],
  [
    'lines',
    'check  now',
    'check one\ntwo now',
    (box) => box.insertText('one\ntwo'),
  ],
  // Without its space the token would not be read as one.
  [
    'a pasted token',
    'check  now',
    'check  /skill:plan now',
    () => paste('/skill:plan'),
  ],
  [
    'a new line',
    'check  now',
    'check \n now',
    () => press('Enter', { shiftKey: true }),
  ],
  [
    'a new item',
    '- see  now',
    '- see \n-  now',
    () => press('Enter', { shiftKey: true }),
  ],
  [
    'a word of an input method',
    'check  now',
    'check  now',
    (box) => {
      box
        .editor()!
        .view.dom.dispatchEvent(new CompositionEvent('compositionstart'))
      box
        .editor()!
        .view.dom.dispatchEvent(new CompositionEvent('compositionend'))
    },
  ],
])('puts %s behind a chip that was pressed', async (_, draft, text, put) => {
  const box = await open(draft, [{ ...file('a'), offset: 6 }])
  const { view } = box.editor() ?? {}
  if (!view) throw Error('no editor')
  await act(async () => {
    view.state.doc.descendants((node, at) => {
      if (node.attrs.id !== 'a') return
      view.dispatch(
        view.state.tr.setSelection(NodeSelection.create(view.state.doc, at)),
      )
    })
  })
  await act(async () => void (await put(box)))
  const sent = box.read()
  expect(sent.text).toBe(text)
  expect(sent.chips[0]).toEqual({ id: 'a', offset: 6 })
  expect(view.state.selection).toBeInstanceOf(TextSelection)
})

it.each(['one\r\ntwo', 'one\rtwo', 'one\ntwo'])(
  'takes %j from a dictation tool as two lines',
  async (data) => {
    const { view } = (await open('')).editor()!
    await act(async () => {
      const event = new InputEvent('beforeinput', {
        inputType: 'insertText',
        data,
        cancelable: true,
      })
      view.someProp('handleDOMEvents', (on) => on.beforeinput?.(view, event))
      expect(event.defaultPrevented).toBe(true)
    })
    expect(saved()).toBe('one\ntwo')
  },
)

// Prevents: `/skill:reviewplease`, while the box shows the skill.
describe("words right beside a skill's chip", () => {
  const write = async (
    draft: string,
    side: 0 | 1,
    text: string,
    chips = '',
  ) => {
    const files = chips ? [{ ...file(chips), offset: draft.length }] : []
    const { view } = (await open(draft, files)).editor()!
    let at = -1
    view.state.doc.descendants((node, pos) => {
      if (node.type.name === 'composer-token') at = pos
    })
    await act(async () =>
      view.dispatch(
        view.state.tr.setSelection(
          TextSelection.create(view.state.doc, at + side),
        ),
      ),
    )
    await type(text)
    return ref.current!.read()
  }

  it.each<[string, 0 | 1, string, string]>([
    ['/skill:review now', 1, 'please', '/skill:review please now'],
    ['see /skill:review', 0, 'a b', 'see a b /skill:review'],
    ['/skill:review', 1, '. Then', '/skill:review. Then'],
    ['/skill:review', 1, '.x', '/skill:review .x'],
    ['/skill:review', 1, '-x', '/skill:review -x'],
    ['/skill:a /skill:b', 0, 'x', '/skill:a x /skill:b'],
    ['/skill:review', 0, '(a)', '(a) /skill:review'],
    ['/skill:review', 0, '"', '" /skill:review'],
    ['/skill:review', 0, '😀', '😀 /skill:review'],
    ['/skill:review', 0, '(', '(/skill:review'],
    ['/skill:review', 0, '~', '~ /skill:review'],
    ['/skill:review', 0, '**', '** /skill:review'],
    ['/skill:review it**', 0, '**', '**/skill:review it**'],
    ['/skill:review', 0, 'x**', 'x** /skill:review'],
  ])('in %j, on side %d: %j', async (draft, side, text, sent) => {
    expect((await write(draft, side, text)).text).toBe(sent)
    expect(saved()).toBe(sent)
  })

  // Prevents: the draft is taken for the one it was opened from.
  it('tells them from a skill whose name they spell', async () => {
    const { view } = (await open('/skill:reviewplease')).editor()!
    const { schema } = view.state
    const [review] = openDraft(schema, '/skill:review').doc.firstChild!.children
    await act(async () =>
      view.dispatch(
        view.state.tr.replaceWith(1, 2, [review, schema.text('please')]),
      ),
    )
    expect(saved()).toBe('/skill:review please')
  })

  it('writes one space between two skills', async () => {
    const { view } = (await open('/skill:a /skill:b')).editor()!
    await act(async () => view.dispatch(view.state.tr.delete(2, 3)))
    expect(view.state.doc.textContent).toBe('')
    expect(ref.current!.read().text).toBe('/skill:a /skill:b')
  })

  it('reads a skill that is typed in front of another one to its end', async () => {
    const { text } = await write('/skill:a', 0, '/skill:review ')
    expect(text).toBe('/skill:review /skill:a')
  })

  it('leaves bold words bold', async () => {
    const { view } = (await open('/skill:review please')).editor()!
    await act(async () => {
      ref.current!.editor()!.commands.selectAll()
      ref.current!.editor()!.commands.toggleBold()
    })
    await act(async () =>
      view.dispatch(
        view.state.tr.setSelection(TextSelection.atStart(view.state.doc)),
      ),
    )
    expect(ref.current!.read().text).toBe('**/skill:review please**')
  })

  it('keeps the place of a file behind them', async () => {
    const { text, chips } = await write('/skill:review now', 1, 'please', 'a')
    expect(text).toBe('/skill:review please now')
    expect(chips).toEqual([{ id: 'a', offset: text.length }])
  })

  // Prevents: two items become one, as the edit is measured without the space.
  it('nests the item below them, and takes that back', async () => {
    await write('- /skill:review\n- next', 1, 'please')
    await act(async () => {
      const { view } = ref.current!.editor()!
      view.dispatch(
        view.state.tr.setSelection(TextSelection.atEnd(view.state.doc)),
      )
    })
    await press('Tab')
    expect(saved()).toBe('- /skill:review please\n  - next')
    await press('Tab', { shiftKey: true })
    expect(saved()).toBe('- /skill:review please\n- next')
  })

  it('copies them with the space', async () => {
    await write('/skill:review now', 1, 'please')
    const { view } = ref.current!.editor()!
    await act(async () => ref.current!.editor()!.commands.selectAll())
    const { from, to } = view.state.selection
    expect(copiedDraft(view.state.doc, from, to).text).toBe(
      '/skill:review please now',
    )
  })
})

it('puts lines from a dictation tool where the browser says', async () => {
  const { view } = (await open('a old b')).editor()!
  const text = view.domAtPos(1).node.firstChild ?? view.domAtPos(1).node
  const event = new InputEvent('beforeinput', {
    inputType: 'insertText',
    data: 'New.\nMore.',
    cancelable: true,
  })
  Object.assign(event, {
    getTargetRanges: () => [
      {
        startContainer: text,
        startOffset: 2,
        endContainer: text,
        endOffset: 5,
      },
    ],
  })
  await act(async () => {
    view.someProp('handleDOMEvents', (on) => on.beforeinput?.(view, event))
  })
  expect(saved()).toBe('a New.\nMore. b')
})

it('breaks the line on every Enter that does not send', async () => {
  await open('one')
  await press('Enter', { altKey: true })
  await type('two')
  expect(saved()).toBe('one\ntwo')
  expect(submit).not.toHaveBeenCalled()
})

it('replaces a selection with a dictated word, whatever the word', async () => {
  const handle = await open('use this now')
  await act(async () =>
    handle.editor()!.commands.setTextSelection({ from: 5, to: 9 }),
  )
  const { view } = handle.editor()!
  const taken = view.someProp('handleTextInput', (f) =>
    f(view, 5, 9, 'constructor', () => view.state.tr),
  )
  expect(taken).toBeFalsy()
})

it('takes a finished token back with the letters it was typed with', async () => {
  const clock = vi.spyOn(Date, 'now').mockReturnValue(1_000_000)
  const handle = await open('')
  for (const [at, text] of [
    [0, 'a @fn(a::'],
    [3, 'b)'],
    [6, ' z'],
  ] as const) {
    clock.mockReturnValue(1_000_000 + at * 1000)
    await type(text)
  }
  expect(host.querySelector('[data-function-id]')).not.toBeNull()
  while (handle.editor()!.can().undo()) {
    await act(async () => handle.editor()!.commands.undo())
  }
  expect(saved()).toBe('')
  while (handle.editor()!.can().redo()) {
    await act(async () => handle.editor()!.commands.redo())
  }
  expect(saved()).toBe('a @fn(a::b) z')
  clock.mockRestore()
})

it('takes the caret once a chat that opened locked is ready', async () => {
  await open('hello', [], true, true)
  expect(document.activeElement).not.toBe(ref.current!.editor()!.view.dom)
  await open('hello', [], false, true)
  expect(document.activeElement).toBe(ref.current!.editor()!.view.dom)
})

it('takes chips out whose files are gone', async () => {
  const handle = await open('one two', [
    { ...file('a'), offset: 0 },
    { ...file('b'), offset: 4 },
  ])
  await act(async () => handle.removeChips(new Set(['b'])))
  expect(onChange.mock.lastCall).toEqual([
    'one two',
    ['a'],
    new Map([['a', 0]]),
    false,
  ])
})

const paste = (text: string) =>
  act(async () => {
    const view = ref.current!.editor()!.view
    const event = new Event('paste', { cancelable: true }) as ClipboardEvent
    Object.assign(event, { clipboardData: { getData: () => text, files: [] } })
    view.someProp('handlePaste', (f) => f(view, event, Slice.empty, false))
  })

it('sends a pasted diff as it was, also with words behind it', async () => {
  const diff =
    '--- a/x.ts\n+++ b/x.ts\n@@ -1,4 +1,4 @@\n function f() {\n\n-  return a\n+  return b\n }'
  const editor = (await open()).editor()!
  await paste(diff)
  await act(async () => {
    editor.view.dispatch(editor.state.tr.insertText(' ok'))
  })
  expect(serializeEditorDoc(editor.state.doc).value).toBe(`${diff} ok`)
})

// Prevents: a changed line that becomes a list while its indent is corrected.
it.each([
  ['+', ' ', '-old\n+ new'],
  ['-', ' x', '- xold\n+new'],
])(
  'leaves a diff one while you type behind its %s',
  async (sign, keys, lines) => {
    const diff = (changed: string) => `@@ -1,2 +1,2 @@\n${changed}\n context`
    const editor = (await open()).editor()!
    await paste(diff('-old\n+new'))
    let at = 0
    editor.state.doc.descendants((node, pos) => {
      if (node.text?.startsWith(sign)) at = pos + 1
    })
    await act(async () => {
      editor.commands.setTextSelection(at)
    })
    await type(keys)
    expect(serializeEditorDoc(editor.state.doc).value).toBe(diff(lines))
  },
)

it('reads a long diff at once', async () => {
  const lines = Array.from({ length: 4_000 }, (_, i) => `+  line ${i}`)
  const diff = ['@@ -0,0 +1,4000 @@', ...lines].join('\n')
  const doc = COMPOSER_SCHEMA.nodeFromJSON(buildDocJson(diff))
  const places = new Set<number>()
  doc.forEach((_node, pos) => {
    places.add(pos)
  })
  const resolve = vi.spyOn(doc, 'resolve')
  dropDiffHunkLines(doc, places)
  expect(places.size).toBe(0)
  expect(resolve.mock.calls.length).toBeLessThan(10)
})

// Prevents: code pasted into a list or a quote read as its next lines. `|` is
// the caret, before and after.
it.each([
  ['1. a| b\n2. c', '1. a\n```ts\nx\n```\n| b\n\n2. c'],
  ['1. a\n2. |b\n3. c', '1. a\n```ts\nx\n```\n2. |b\n3. c'],
  ['- |', '- \n```ts\nx\n```\n|'],
  ['> a|\n> b', '> a\n```ts\nx\n```\n|\n> b'],
])(
  'ends the list or quote in %j with a pasted code block',
  async (marked, expected) => {
    const value = marked.replace('|', '')
    const handle = await open(value)
    const editor = handle.editor()!
    const map = () => serializeEditorDoc(editor.state.doc)
    const at = flatToPm(map(), markdownToFlat(map(), marked.indexOf('|')))
    await act(async () => editor.commands.setTextSelection(at))
    await paste('```ts\nx\n```')
    const caret = markdownSelection(editor.state).start
    const text = map().value
    expect(`${text.slice(0, caret)}|${text.slice(caret)}`).toBe(expected)
    await act(async () => editor.commands.undo())
    expect(map().value).toBe(value)
  },
)

// Prevents: a paste over a whole list that throws and brings nothing.
it.each(['---\n- a\n- b', '- a\n- b', '- a\n- b\n```\nxx\n```'])(
  'puts a pasted code block over all of the list in %j',
  async (value) => {
    const handle = await open(value)
    const editor = handle.editor()!
    let from = -1
    let to = -1
    editor.state.doc.descendants((node, pos) => {
      if (node.text === 'a') from = pos
      if (node.text === 'b') to = pos + 1
    })
    await act(async () => editor.commands.setTextSelection({ from, to }))
    await paste('```ts\ny\n```')
    expect(handle.read().text).toContain('```ts\ny\n```')
    expect(handle.read().text).not.toMatch(/^- [ab]/m)
    await type('z')
    expect(handle.read().text).toMatch(/```ts\ny\n```\nz/)
  },
)

// Prevents: Tab that leaves the box with a list and code selected.
it('nests the selected items with Tab, and leaves code between them alone', async () => {
  const handle = await open('- a\n```yaml\nsteps:\n  - b\n```\n- c')
  const editor = handle.editor()!
  await act(async () => editor.commands.selectAll())
  await press('Tab')
  expect(saved()).toBe('  - a\n```yaml\nsteps:\n  - b\n```\n  - c')
})

// Prevents: a line that is cut and pasted back joined to the next one.
it('copies a line with its break, but without the next marker', async () => {
  const handle = await open('- one\n- two')
  const editor = handle.editor()!
  await act(async () => editor.commands.setTextSelection({ from: 3, to: 10 }))
  const setData = vi.fn()
  await act(async () => {
    const event = new Event('copy', { cancelable: true }) as ClipboardEvent
    Object.assign(event, { clipboardData: { setData, files: [] } })
    editor.view.someProp('handleDOMEvents', (events) =>
      events.copy?.(editor.view, event),
    )
  })
  expect(setData).toHaveBeenCalledWith('text/plain', '- one\n')
})

// A drag leaves the code styled; a caret in it shows its backticks, which
// count one place each.
it.each([
  ['at the caret', 9, 9, 'run `fooone #file(a.ts) bar` out'],
  ['over a keyboard selection', 6, 9, 'run `one #file(a.ts) bar` out'],
  ['over a mouse selection', 5, 8, 'run `one #file(a.ts) bar` out'],
])('keeps a paste %s in inline code', async (place, from, to, expected) => {
  const value = 'run `foo bar` out'
  const handle = await open(value)
  const editor = handle.editor()!
  await act(async () => {
    if (place.includes('mouse')) {
      // Outside its box, so ProseMirror sets no caret: only the button is held.
      editor.view.dom.dispatchEvent(
        new MouseEvent('mousedown', { clientX: 99, clientY: 99 }),
      )
    } else {
      editor.commands.setTextSelection(7)
    }
    editor.commands.setTextSelection({ from, to })
  })
  await paste('one\n#file(a.ts)')
  await act(async () => {
    document.dispatchEvent(new MouseEvent('mouseup', { bubbles: true }))
  })
  expect(handle.read().text).toBe(expected)
  expect(host.querySelector('[data-file-path]')).toBeNull()
  await act(async () => editor.commands.undo())
  expect(handle.read().text).toBe(value)
})

it('puts the file of a prompt pasted into inline code behind its words', async () => {
  const handle = await open('run `foo bar` out')
  const editor = handle.editor()!
  await act(async () => editor.commands.setTextSelection(7))
  await act(async () => editor.commands.setTextSelection(9))
  await act(async () => handle.insertText('one\ntwo', [{ id: 'a', offset: 3 }]))
  await act(async () => editor.commands.setTextSelection(1))
  expect(handle.read()).toEqual({
    text: 'run `fooone two  bar` out',
    chips: [{ id: 'a', offset: 'run `fooone two'.length }],
  })
})

it('pastes lines behind the code that ends a loaded draft as lines', async () => {
  const handle = await open()
  await act(async () => handle.load('run `npm test`'))
  await paste(' one\ntwo')
  expect(saved()).toBe('run `npm test` one\ntwo')
})

it.each([
  [
    'its word is done',
    () => {
      const { dom } = ref.current!.editor()!.view
      dom.dispatchEvent(new CompositionEvent('compositionend'))
    },
  ],
  ['another draft is opened', () => ref.current!.load('other')],
  ['the editor goes away', () => root.render(null)],
])('waits for an input method until %s', async (_until, end) => {
  const handle = await open('hello')
  const { signal } = new AbortController()
  expect(handle.waitForComposition(signal)).toBeUndefined()
  const { dom } = handle.editor()!.view
  dom.dispatchEvent(new CompositionEvent('compositionstart'))
  const done = vi.fn()
  // Two pictures can wait at once.
  void handle.waitForComposition(signal)?.then(done)
  void handle.waitForComposition(signal)?.then(done)
  await act(async () => {})
  expect(done).not.toHaveBeenCalled()
  await act(async () => end())
  expect(done).toHaveBeenCalledTimes(2)
})

it('waits for an input method no longer than it is told to', async () => {
  const handle = await open('hello')
  const { dom } = handle.editor()!.view
  dom.dispatchEvent(new CompositionEvent('compositionstart'))
  const limit = new AbortController()
  const wait = handle.waitForComposition(limit.signal)
  limit.abort()
  await expect(wait).resolves.toBeUndefined()
  expect(handle.waitForComposition(limit.signal)).toBeUndefined()
})

it.each([
  ['a file', (h: DraftEditorHandle) => h.insertChips(['a'], 'caret'), '---\n '],
  ['words', (h: DraftEditorHandle) => h.append('it', true), '---\nit '],
  ['a quote', (h: DraftEditorHandle) => h.append('> it', false), '---\n> it'],
])('keeps a divider when %s comes below it', async (_what, add, expected) => {
  const handle = await open('---')
  await act(async () => add(handle))
  expect(handle.read().text).toBe(expected)
  expect(handle.editor()!.state.doc.firstChild!.type.name).toBe(
    'horizontalRule',
  )
})

it('keeps a pasted token apart from the words around it', async () => {
  await open('see')
  await paste('#file(a.ts)')
  await type('now ')
  await paste('/skill:review')
  await type('er')
  expect(saved()).toBe('see #file(a.ts) now /skill:review er')
})

it('leaves an Escape that ends a composition to the IME', async () => {
  await open('hello')
  const { dom } = ref.current!.editor()!.view
  const seen = vi.fn()
  host.addEventListener('keydown', seen)
  dom.dispatchEvent(new CompositionEvent('compositionstart'))
  keydown({ key: 'Escape' })
  expect(seen).not.toHaveBeenCalled()
  expect(menu).not.toHaveBeenCalled()
  dom.dispatchEvent(new CompositionEvent('compositionend'))
  // Safari ends the composition first and sends its key after it.
  keydown({ key: 'Escape', keyCode: 229 })
  expect(seen).not.toHaveBeenCalled()
  keydown({ key: 'Escape' })
  expect(seen).toHaveBeenCalledTimes(1)
})

it('says when it is locked and takes the caret back afterwards', async () => {
  const handle = await open('hello')
  const { dom } = handle.editor()!.view
  dom.focus()
  await open('hello', [], true)
  expect(dom.getAttribute('aria-readonly')).toBe('true')
  dom.blur()
  await open('hello')
  expect(dom.hasAttribute('aria-readonly')).toBe(false)
  expect(document.activeElement).toBe(dom)

  await open('hello', [], true)
  const other = host.appendChild(document.createElement('input'))
  other.focus()
  await open('hello')
  expect(document.activeElement).toBe(other)
})

it('ignores an undo meant for another field', async () => {
  await open()
  await type('typed')
  const event = new InputEvent('beforeinput', {
    inputType: 'historyUndo',
    bubbles: true,
    cancelable: true,
  })
  await act(async () => {
    host.querySelector('.composer-editor')!.dispatchEvent(event)
  })
  expect(event.defaultPrevented).toBe(true)
  expect(saved()).toBe('typed')
})

it('puts brackets and marks around a selection, also over lines', async () => {
  const handle = await open('one\ntwo')
  await act(async () => handle.editor()!.commands.selectAll())
  await act(async () =>
    handle.editor()!.commands.setTextSelection({ from: 1, to: 9 }),
  )
  await type('*')
  expect(saved()).toBe('*one\ntwo*')
  await type('(')
  expect(saved()).toBe('*(one\ntwo)*')
})

it.each([
  ['word', '(', '(word)'],
  ['word', '`', '`word`'],
  ['see **bold**', '(', '(see **bold**)'],
  ['one\ntwo', '"', '"one\ntwo"'],
  ['- one\n  two', '(', '- (one\n  two)'],
  ['---\nword', '(', '---\n(word)'],
  ['```\ncode\n```', '(', '```\n(code)\n```'],
  ['one\n```\ncode\n```', '{', '{one\n```\ncode}\n```'],
  ['مرحبا', '«', '«مرحبا»'],
])(
  'wraps all of %j in the %s typed after Select All',
  async (text, key, end) => {
    const handle = await open(text)
    await act(async () => handle.editor()!.commands.selectAll())
    await type(key)
    expect(saved()).toBe(end)
    await act(async () => handle.editor()!.commands.undo())
    expect(saved()).toBe(text)
  },
)

it('wraps after Select All when the browser reports only the text', async () => {
  const handle = await open('word')
  await act(async () => handle.editor()!.commands.selectAll())
  const { view } = handle.editor()!
  await act(async () => {
    view.someProp('handleTextInput', (f) =>
      f(view, 1, 5, '(', () => view.state.tr),
    )
  })
  expect(saved()).toBe('(word)')
})

it('replaces a chip with what is typed after Select All, until an undo', async () => {
  const handle = await open('see it', [{ ...file('a'), offset: 4 }])
  await act(async () => handle.editor()!.commands.selectAll())
  await type('(')
  expect(onChange.mock.lastCall).toEqual(['(', [], undefined, false])
  await act(async () => handle.editor()!.commands.undo())
  expect(onChange.mock.lastCall).toEqual([
    'see it',
    ['a'],
    new Map([['a', 4]]),
    true,
  ])
})

it('reports nothing while the caret only steps into styled words', async () => {
  const handle = await open('see **bold**')
  await act(async () => handle.editor()!.commands.setTextSelection(6))
  await act(async () => handle.editor()!.commands.setTextSelection(1))
  expect(onChange).not.toHaveBeenCalled()
})

it('appends below the draft, and leaves the caret there if asked', async () => {
  const handle = await open('  ')
  await act(async () => handle.append('new', false))
  expect(saved()).toBe('new')
  await act(async () => handle.editor()!.commands.setTextSelection(2))
  await act(async () => handle.append('more', false, true))
  await type('!')
  expect(saved()).toBe('n!ew\nmore')
})

it('keeps the caret on its side of a chip', async () => {
  const handle = await open('- one\n- x', [{ ...file('a'), offset: 8 }])
  const editor = handle.editor()!
  const chipAt = () => {
    let at = -1
    editor.state.doc.descendants((node, pos) => {
      if (node.attrs.id === 'a') at = pos
    })
    return at
  }
  for (const side of [0, 1]) {
    await act(async () => editor.commands.setTextSelection(chipAt() + side))
    await act(async () => handle.append('more', false, true))
    expect(editor.state.selection.from).toBe(chipAt() + side)
    await press('Tab')
    expect(editor.state.selection.from).toBe(chipAt() + side)
    await press('Tab', { shiftKey: true })
    expect(editor.state.selection.from).toBe(chipAt() + side)
  }
})

it.each(['`npm test` fails', 'see **this** now', 'run `b`'])(
  'keeps chips outside the styled words of %j',
  async (text) => {
    const edges = [...text.matchAll(/`[^`]+`|\*\*[^*]+\*\*/g)].flatMap((m) => [
      m.index,
      m.index + m[0].length,
    ])
    const chips = edges.map((offset, i) => ({ id: `f${i}`, offset }))
    const draft = `- ${text}`
    const at = chips.map(({ id, offset }) => ({ id, offset: offset + 2 }))
    const handle = await open(
      draft,
      at.map(({ id, offset }) => ({ ...file(id), offset })),
    )
    expect(handle.read()).toEqual({ text: draft, chips: at })
    await press('Tab')
    await press('Tab', { shiftKey: true })
    expect(handle.read()).toEqual({ text: draft, chips: at })
  },
)

it.each(['ship **bold**', 'run `npm test`', 'see **bold** now'])(
  'leaves the caret in %j while lines are appended below',
  async (text) => {
    const handle = await open(text)
    const editor = handle.editor()!
    // In the middle of the styled word, where its Markdown is shown.
    let at = 0
    editor.state.doc.descendants((node, pos) => {
      if (/bold|npm/.test(node.text ?? ''))
        at = pos + node.text!.search(/bold|npm/) + 2
    })
    await act(async () => editor.commands.setTextSelection(at))
    await act(async () => {
      handle.append('> Side chat\n\none', false, true)
      handle.append('two', false, true)
    })
    await type('Z')
    expect(saved()?.split('\n')[0]).toBe(
      text.replace(
        /bold|npm/,
        (word) => `${word.slice(0, 2)}Z${word.slice(2)}`,
      ),
    )
    expect(saved()).toContain('one\ntwo')
  },
)

it('keeps the end of a selection when Tab nests its lines', async () => {
  const text = '- one\n- two x\n- three'
  const handle = await open(text, [{ ...file('a'), offset: text.indexOf('x') }])
  const editor = handle.editor()!
  const place = (word: string) => {
    let at = 0
    editor.state.doc.descendants((node, pos) => {
      if (node.text?.startsWith(word)) at = pos
    })
    return at
  }
  await act(async () =>
    editor.commands.setTextSelection({
      from: place('two') + 1,
      to: place('three') + 2,
    }),
  )
  await press('Tab')
  await type('Z')
  expect(saved()).toContain('thZree')
})

it('takes a lost chip out of the undo history too', async () => {
  const handle = await open('- one\n- two')
  await act(async () => handle.insertChips(['a'], 'caret'))
  await act(async () => handle.removeChips(new Set(['a'])))
  await act(async () => handle.editor()!.commands.undo())
  expect(onChange.mock.lastCall?.[1]).toEqual([])
})

it('tells its listeners of a draft that was loaded', async () => {
  const handle = await open('mine')
  const heard = vi.fn()
  handle.editor()!.on('transaction', heard)
  await act(async () => handle.load('queued'))
  expect(heard).toHaveBeenCalled()
})

it('types on outside a styled word at the end, after Tab and a load', async () => {
  const handle = await open('- one\n- see **this**')
  await press('Tab')
  await type(' now')
  expect(saved()).toBe('- one\n  - see **this** now')
  for (const text of ['see **this**', 'run `npm test`']) {
    await act(async () => handle.load(text))
    await type(' now')
    expect(saved()).toBe(`${text} now`)
  }
})

it('appends a reply with blank lines and code as it is', async () => {
  const reply =
    '> Side chat\n\nUse this:\n\n```js\nif (a) {\n\n  b()\n}\n```\n\nThen run it.'
  for (const [text, block, expected] of [
    ['mine', `\n${reply}`, `mine\n\n${reply}`],
    ['', reply, reply],
  ]) {
    const handle = await open('')
    await act(async () => handle.load(text))
    await act(async () => handle.append(block, false, true))
    expect(saved()).toBe(expected)
  }
})

it.each([
  ['bol', 'd it', '**bold it**'],
  ['bold', '', '**bold**'],
])(
  'goes on in the style the caret is in after Tab',
  async (word, rest, end) => {
    const handle = await open('- one\n- see ')
    await act(async () => handle.editor()!.commands.toggleBold())
    await type(word)
    await press('Tab')
    if (rest) await type(rest)
    expect(saved()).toBe(`- one\n  - see ${end}`)
  },
)

it('keeps a line that goes on in a list item, with its chip', async () => {
  const text = '1. first\n   more **bold** x\n2. second'
  const offset = text.indexOf('x')
  const handle = await open(text, [{ ...file('a'), offset }])
  expect(handle.read()).toEqual({ text, chips: [{ id: 'a', offset }] })
  await act(async () => handle.editor()!.commands.setTextSelection(3))
  await type('!')
  expect(saved()).toBe(text.replace('first', '!first'))
  await act(async () => handle.editor()!.commands.focus('end'))
  await type('s')
  expect(saved()).toBe(`${text.replace('first', '!first')}s`)
  await press('Tab')
  await press('Tab', { shiftKey: true })
  expect(saved()).toBe(`${text.replace('first', '!first')}s`)
  expect(onChange.mock.lastCall?.[1]).toEqual(['a'])
})

it.each([
  ['make **bold** now', 'ld', 'make **bo ld** now'],
  ['run `npm test` x', 'm te', 'run `np m test` x'],
  ['make **bold** now', 'w', 'make **bold** no w'],
])(
  'puts a file into %j without breaking its styled words',
  async (text, at, end) => {
    const handle = await open(text)
    const editor = handle.editor()!
    let pos = 0
    editor.state.doc.descendants((node, start) => {
      if (node.text?.includes(at)) pos = start + node.text.lastIndexOf(at)
    })
    // The caret first shows the Markdown around it, as it does for a person.
    await act(async () => editor.commands.setTextSelection(pos))
    await act(async () => handle.insertChips(['a'], 'caret'))
    await act(async () => editor.commands.setTextSelection(1))
    expect(saved()).toBe(end)
    expect(handle.read().chips).toEqual([
      { id: 'a', offset: end.indexOf(` ${at}`) },
    ])
    expect(host.querySelector('.composer-rich')!.textContent).not.toMatch(
      /[*`]/,
    )
    await act(async () => editor.commands.undo())
    expect(saved()).toBe(text)
  },
)

it('puts a file where a selected rule was, and leaves the code after it', async () => {
  const text = 'a\n\n---\n```\ncode\n```'
  const handle = await open(text)
  const editor = handle.editor()!
  let rule = 0
  editor.state.doc.descendants((node, pos) => {
    if (node.type.name === 'horizontalRule') rule = pos
  })
  await act(async () => editor.commands.setNodeSelection(rule))
  await act(async () => handle.insertChips(['a'], 'caret'))
  const { lastChild } = editor.state.doc
  expect(lastChild!.type.name).toBe('codeBlock')
  expect(lastChild!.textContent).toBe('code')
  expect(saved()).toBe('a\n\n \n```\ncode\n```')
  await act(async () => editor.commands.undo())
  expect(handle.read().text).toBe(text)
})

it('comes up when TipTap took the first editor away before it was on the page', async () => {
  // TipTap ends an editor that isn't mounted within a millisecond. A slow start
  // is a render that takes longer than that.
  vi.useFakeTimers()
  let slow = true
  function SlowStart() {
    if (slow) vi.advanceTimersByTime(5)
    slow = false
    return null
  }
  const seen = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <DraftEditor
          ref={ref}
          onEditor={seen}
          initialText="kept"
          initialChips={[]}
          placeholder=""
          ariaLabel="message"
          disabled={false}
          autoFocus
          chips={{ attachments: [] }}
          keys={{ sendKey: 'enter', submit, menu, history }}
          onChange={onChange}
          onPaste={() => false}
          onCopy={onCopy}
        />
        <SlowStart />
      </TooltipProvider>,
    )
  })
  await act(async () => {
    vi.advanceTimersByTime(5)
  })
  vi.useRealTimers()
  expect(seen.mock.calls[0]).toEqual([null])
  expect(ref.current?.editor()?.isDestroyed).toBe(false)
  expect(seen).toHaveBeenLastCalledWith(ref.current?.editor())
  expect(host.textContent).toContain('kept')
  await type('!')
  expect(saved()).toBe('kept!')
})

it('keeps a file before the words it stood at when an indent is tidied', async () => {
  const chip = { ...file('a'), offset: '- a\n    '.length }
  await open('- a\n    b', [chip])
  expect(ref.current?.read()).toEqual({
    text: '- a\n  b',
    chips: [{ id: 'a', offset: '- a\n  '.length }],
  })
})

// regression: #55105 pasting lines into an empty item kept only the first pasted line in the list
it.each([
  ['- a\n- b\n- c', '- a\n- b\n- c'],
  ['- a\n- b\n', '- a\n- b\n- '],
  ['- a\n- b\n\n', '- a\n- b\n- \n- '],
  ['  + a\n    * nested\n  * b\n', '- a\n  * nested\n- b\n- '],
  [
    'First example line.\nSecond example line.\nThird example line.\nFourth example line.',
    '- First example line.\n- Second example line.\n- Third example line.\n- Fourth example line.',
  ],
])(
  'pastes %j into an empty list item as separate items',
  async (pasted, items) => {
    const handle = await open('- test\n- test\n- \n- test')
    const editor = handle.editor()!
    let emptyItemAt = -1
    editor.state.doc.descendants((node, pos) => {
      if (
        emptyItemAt === -1 &&
        node.type.name === 'paragraph' &&
        node.content.size === 0
      ) {
        emptyItemAt = pos + 1
      }
    })
    expect(emptyItemAt).toBeGreaterThan(0)
    await act(async () => {
      editor.commands.setTextSelection(emptyItemAt)
    })
    await paste(pasted)
    const serialized = serializeEditorDoc(editor.state.doc).value
    expect(serialized).toBe(`- test\n- test\n${items}\n- test`)
    const rebuilt = editor.schema.nodeFromJSON(buildDocJson(serialized))
    expect(editor.state.doc.toString()).toBe(rebuilt.toString())
  },
)

it.each([
  ['* a\n* [x] b', '- a\n* [x] b', ''],
  ['* a\n  - [x', '- a\n  * [x] b', '] b'],
])(
  'keeps pasted marker when normalizing %j would change item type',
  async (pasted, items, target) => {
    const handle = await open(`- test\n- ${target}\n- test`)
    const editor = handle.editor()!
    let at = -1
    editor.state.doc.descendants((node, pos) => {
      if (
        at === -1 &&
        node.type.name === 'paragraph' &&
        node.textContent === target
      )
        at = pos + 1
    })
    expect(at).toBeGreaterThan(0)
    await act(async () => {
      editor.commands.setTextSelection(at)
    })
    await paste(pasted)
    const serialized = serializeEditorDoc(editor.state.doc).value
    expect(serialized).toBe(`- test\n${items}\n- test`)
    const rebuilt = editor.schema.nodeFromJSON(buildDocJson(serialized))
    expect(editor.state.doc.toString()).toBe(rebuilt.toString())
  },
)

it.each([
  [
    '1. a\n2. b\n   - c',
    '8. x\n9. \n10. y\n    - z',
    '8. x\n9. a\n10. b\n    - c\n11. y\n    - z',
  ],
  [
    '1. a\n2. b\n   - c\n3. d',
    '8. x\n9. \n10. y\n    - z',
    '8. x\n9. a\n10. b\n    - c\n11. d\n12. y\n    - z',
  ],
  [
    '  1. parent\n     - child',
    '9. x\n10. \n11. y',
    '9. x\n10. parent\n    - child\n11. y',
  ],
  [
    '    * a\n      + a1\n  + b',
    '- parent\n  - \n  - after',
    '- parent\n  - a\n    + a1\n  - b\n  - after',
  ],
])(
  'pastes %j into %j keeping nested items aligned',
  async (pasted, initial, expected) => {
    const handle = await open(initial)
    const editor = handle.editor()!
    let emptyItemAt = -1
    editor.state.doc.descendants((node, pos) => {
      if (
        emptyItemAt === -1 &&
        node.type.name === 'paragraph' &&
        node.content.size === 0
      ) {
        emptyItemAt = pos + 1
      }
    })
    await act(async () => {
      editor.commands.setTextSelection(emptyItemAt)
    })
    await paste(pasted)
    const serialized = serializeEditorDoc(editor.state.doc).value
    expect(serialized).toBe(expected)
    const rebuilt = editor.schema.nodeFromJSON(buildDocJson(serialized))
    expect(editor.state.doc.toString()).toBe(rebuilt.toString())
  },
)

it.each([
  ['- [x] built', 'built', '- [ ] test\n', '- [ ] test\n- [x] built'],
  ['- [ ] next', 'next', '- [x] built\n', '- [x] built\n- [ ] next'],
  ['- [x] shipped', 'shipped', 'Ready\n', '- [ ] Ready\n- [x] shipped'],
  ['- [x] done', 'done', 'Ready\n', '- [x] Ready\n- [ ] ', 'replace'],
  ['- [x] ', '', 'Ready\n', '- [x] Ready\n- [ ] '],
  [
    '- [ ] later',
    'later',
    '- [X] done\n- [ ] do ',
    '- [X] done\n- [ ] do later',
  ],
  [
    '- verbose\n- -help\n- version',
    '-help',
    '-',
    '- verbose\n- --help\n- version',
  ],
  ['1. Intro\n2. May', 'May', '2026. ', '1. Intro\n2. 2026. May'],
])(
  'keeps list markers when pasting at the start of an item in %j',
  async (initial, target, pasted, result, mode = 'insert') => {
    const handle = await open(initial)
    const editor = handle.editor()!
    let at = -1
    editor.state.doc.descendants((node, pos) => {
      if (
        at === -1 &&
        node.type.name === 'paragraph' &&
        node.textContent === target
      )
        at = pos + 1
    })
    expect(at).toBeGreaterThan(0)
    await act(async () => {
      editor.commands.setTextSelection(
        mode === 'replace' ? { from: at, to: at + target.length } : at,
      )
    })
    await paste(pasted)
    expect(serializeEditorDoc(editor.state.doc).value).toBe(result)
  },
)
