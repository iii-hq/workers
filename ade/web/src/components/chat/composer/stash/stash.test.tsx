// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { fakeIndexedDb } from '@/lib/indexed-db.fixture'
import * as store from '@/lib/prompt-stash'
import type { Attachment } from '@/types/chat'
import { RichComposerFromProps } from '../tiptap/like-classic/props.fixture'

type Props = ComponentProps<typeof RichComposerFromProps>
let root: Root
const onSubmit = vi.fn()
const onTextChange = vi.fn()
const onAttachmentsChange = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('indexedDB', fakeIndexedDb())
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
  vi.clearAllMocks()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const settle = () => act(async () => new Promise((r) => setTimeout(r, 5)))
const render = async (props: Partial<Props> = {}) => {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <RichComposerFromProps
          composerId="a"
          model="made-up::model"
          modelOptions={[]}
          permissionMode="manual"
          thinkingLevel="default"
          onModelChange={vi.fn()}
          onThinkingLevelChange={vi.fn()}
          onPermissionModeChange={vi.fn()}
          onSubmit={onSubmit}
          onTextChange={onTextChange}
          onAttachmentsChange={onAttachmentsChange}
          autoFocus
          {...props}
        />
        <input id="other" />
      </TooltipProvider>,
    ),
  )
  await settle()
}
const field = () => document.querySelector<HTMLElement>('.composer-rich')!
const editor = () =>
  (field() as unknown as { editor: import('@tiptap/core').Editor }).editor
const words = () => [...field().children].map((p) => p.textContent).join('\n')
const type = (text: string) =>
  act(async () => {
    editor().view.focus()
    editor().view.dispatch(editor().state.tr.insertText(text))
  })
// jsdom is no Mac: Mod is Ctrl.
const press = async (
  key: string,
  init: KeyboardEventInit = {},
  on: Element = field(),
) => {
  const event = new KeyboardEvent('keydown', {
    key,
    bubbles: true,
    cancelable: true,
    ...init,
  })
  await act(async () => void on.dispatchEvent(event))
  await settle()
  return event
}
const save = (on?: Element) => press('s', { ctrlKey: true }, on)
const badge = () => document.querySelector<HTMLElement>('[data-stash-badge]')
const rows = () =>
  [...document.querySelectorAll('[data-stash-restore]')].map(
    (row) => row.textContent,
  )
/** What lies in the browser, also under the name of a page. */
const storedCount = () =>
  new Promise<number>((resolve) => {
    const request = indexedDB.open('iii-prompt-stash', 1)
    request.onsuccess = () => {
      const count = request.result
        .transaction('entries')
        .objectStore('entries')
        .count()
      count.onsuccess = () => resolve(count.result)
    }
  })
const stashed = async (...texts: string[]) => {
  for (const text of texts) {
    await act(async () => store.stashPrompt(text, []))
    await settle()
  }
}

const undo = async () => {
  const button = [...document.querySelectorAll('button')].find(
    ({ textContent }) => textContent === 'Undo',
  )
  await act(async () => button?.click())
  await settle()
}

it('puts the draft aside and gets it back with the same keys', async () => {
  await render()
  await type('one two')
  expect((await save()).defaultPrevented).toBe(true)
  expect(words()).toBe('')
  expect(onTextChange).toHaveBeenLastCalledWith('')
  expect(badge()?.textContent).toBe('Stash1')
  await save()
  expect(words()).toBe('one two')
  expect(badge()).toBeNull()
})

it('brings files back in their places, with their bytes', async () => {
  const file: Attachment = {
    id: 'f',
    name: 'plan.txt',
    size: 4,
    type: 'text/plain',
    offset: 4,
    file: new File(['plan'], 'plan.txt', { type: 'text/plain' }),
  }
  await render({ initialText: 'see it', initialAttachments: [file] })
  await save()
  expect(onAttachmentsChange).toHaveBeenLastCalledWith([], {
    reason: 'remove',
  })
  await save()
  const [[back]] = onAttachmentsChange.mock.lastCall as [Attachment[]]
  expect(back).toMatchObject({ name: 'plan.txt' })
  expect(back.id).not.toBe('f')
  expect(back.attachmentId).toBeUndefined()
  expect(await back.file?.text()).toBe('plan')
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0]).toMatchObject({
    text: 'see it',
    attachments: [{ name: 'plan.txt', offset: 4 }],
  })
})

it('adds a stashed one below what is written', async () => {
  await render()
  await stashed('older', 'newer')
  await save()
  expect(rows()).toEqual(['newer', 'older'])
  await press('ArrowDown')
  await press('Enter')
  expect(words()).toBe('older')
  expect(rows()).toEqual([])
  await act(async () => badge()?.click())
  await press('Enter')
  expect(words()).toMatch(/^older\n+newer$/)
})

it('brings files back below what is written, each with a name of its own', async () => {
  const mine: Attachment = {
    id: 'mine',
    name: 'plan.txt',
    size: 4,
    type: 'text/plain',
    file: new File(['mine'], 'plan.txt', { type: 'text/plain' }),
  }
  await render({ initialText: 'written here', initialAttachments: [mine] })
  const data = new File(['plan'], 'plan.txt', { type: 'text/plain' })
  await act(async () => {
    await store.stashPrompt('see it', [
      { name: 'plan.txt', type: 'text/plain', data },
    ])
  })
  await settle()
  await act(async () => badge()?.click())
  await press('Enter')
  expect(words()).toMatch(/written here[\s\S]*\n[\s\S]*see it/)
  await press('Enter')
  const [sent] = onSubmit.mock.calls[0]
  expect(sent.attachments.map(({ name }: Attachment) => name)).toEqual([
    'plan.txt',
    'plan-2.txt',
  ])
  expect(await sent.attachments[1].file?.text()).toBe('plan')
})

it('does not send what waited to go once it is put aside', async () => {
  const waits = { submitBlocked: true, holdSubmit: true }
  await render({ ...waits, initialText: 'not yet' })
  await press('Enter')
  let stored = () => {}
  const put = store.stashPrompt
  vi.spyOn(store, 'stashPrompt').mockImplementation(async (...args) => {
    await new Promise<void>((resolve) => {
      stored = resolve
    })
    return put(...args)
  })
  await save()
  // The chat can send again before the browser has stored it.
  await render({ initialText: 'not yet' })
  await act(async () => stored())
  await settle()
  expect(onSubmit).not.toHaveBeenCalled()
  expect(words()).toBe('')
  expect(await storedCount()).toBe(1)
})

it('Escape closes the list; a deleted one can come back', async () => {
  await render()
  await stashed('one', 'two')
  await save()
  await press('Backspace', { ctrlKey: true })
  expect(rows()).toEqual(['one'])
  await press('Backspace', { ctrlKey: true })
  expect(rows()).toEqual([])
  // Nothing of them is left in the browser, whatever becomes of the page.
  expect(await storedCount()).toBe(0)
  await undo()
  await undo()
  expect(rows()).toEqual(['two', 'one'])
  await press('Escape')
  expect(rows()).toEqual([])
  expect(words()).toBe('')
})

it('goes on with the next one after a deletion', async () => {
  await render()
  await stashed('one', 'two', 'three')
  await save()
  await press('ArrowDown')
  await press('Backspace', { ctrlKey: true })
  await press('Backspace', { ctrlKey: true })
  expect(rows()).toEqual(['three'])
})

it('lets go of a prompt once its chat has saved it', async () => {
  await render({ sessionId: 'c' })
  await stashed('one')
  await save()
  expect(words()).toBe('one')
  expect(await storedCount()).toBe(1)
  await act(async () => store.settleStashedIn('c'))
  await settle()
  expect(await storedCount()).toBe(0)
})

it('does not let go of one that its chat could not save', async () => {
  await render({ sessionId: 'c', initialText: 'pears and plums' })
  await save()
  await save()
  await act(async () => store.settleStashedIn('c', () => false))
  expect(await storedCount()).toBe(1)
  await act(async () => store.settleStashedIn('c', () => true))
  await settle()
  expect(await storedCount()).toBe(0)
})

it('does not let go of one while its words are going in', async () => {
  await render({ sessionId: 'c' })
  await stashed('pears')
  await type('plums')
  // A new chat saves with every change, and has room for all but the prompt.
  onTextChange.mockImplementation((text: string) =>
    store.settleStashedIn('c', () => !text.includes('pears')),
  )
  await act(async () => badge()?.click())
  await press('Enter')
  onTextChange.mockReset()
  expect(words()).toMatch(/^plums\n+pears$/)
  expect(await storedCount()).toBe(1)
})

it('opens no menu for a prompt that is a command, and Enter sends it', async () => {
  await render({ harness: 'claude-code', initialText: '/comp' })
  await save()
  await save()
  expect(words()).toBe('/comp')
  expect(document.querySelector('[data-composer-menu]')).toBeNull()
  await press('Enter')
  expect(onSubmit).toHaveBeenCalledOnce()
  expect(onSubmit.mock.lastCall?.[0]).toMatchObject({ text: '/comp' })
})

it('forgets the message it had brought back once that is stashed', async () => {
  const sent = {
    prompts: () => [
      { id: '1', text: 'an older one', files: 0 },
      { id: '2', text: 'the last one', files: 0 },
    ],
    waits: false,
    loadingEarlier: false,
    earlierFailed: false,
  }
  await render({ sent } as Partial<Props>)
  await press('ArrowUp')
  expect(words()).toBe('the last one')
  await save()
  await save()
  expect(words()).toBe('the last one')
  await press('ArrowUp')
  expect(words()).toBe('the last one')
})

it('leaves the keys to whoever writes on', async () => {
  await render()
  await stashed('one', 'two')
  await type('mine')
  await act(async () => badge()?.click())
  // It deletes a word of the draft.
  await press('Backspace', { ctrlKey: true })
  expect(rows()).toHaveLength(2)
  await act(async () => {
    field().dispatchEvent(
      new InputEvent('beforeinput', { inputType: 'insertText', bubbles: true }),
    )
  })
  expect(rows()).toEqual([])
  expect(badge()?.textContent).toBe('Stash2')
})

it('closes with the same keys from inside the list', async () => {
  await render()
  await stashed('one', 'two')
  await save()
  const row = document.querySelector<HTMLElement>('[data-stash-restore]')
  await act(async () => row?.focus())
  expect((await save(row as Element)).defaultPrevented).toBe(true)
  expect(rows()).toEqual([])
})

it('says where it is while the caret stays in the draft', async () => {
  await render()
  await stashed('one', 'two')
  await save()
  await press('ArrowDown')
  const said = [...document.querySelectorAll('[role="status"]')]
  expect(said.map((status) => status.textContent)).toContainEqual(
    expect.stringContaining('one, 2 of 2 in the stash'),
  )
})

it('keeps a prompt with files until they are safe', async () => {
  const file = new File(['plan'], 'plan.txt', { type: 'text/plain' })
  await render()
  await act(async () =>
    store.stashPrompt('see', [{ name: 'plan.txt', type: '', data: file }]),
  )
  await settle()
  await save()
  expect(words()).toContain('see')
  expect(badge()).toBeNull()
  expect(await storedCount()).toBe(1)
  await press('Enter')
  await settle()
  expect(await storedCount()).toBe(0)
})

it('keeps the draft when it could not be stored, and says why', async () => {
  await render()
  await type('one')
  vi.stubGlobal('indexedDB', undefined)
  await save()
  expect(words()).toBe('one')
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'Not stashed',
  )
})

it('keeps what was written while it was stored', async () => {
  await render()
  await type('one')
  await act(async () => {
    field().dispatchEvent(
      new KeyboardEvent('keydown', { key: 's', ctrlKey: true, bubbles: true }),
    )
    editor().view.dispatch(editor().state.tr.insertText(' two'))
  })
  await settle()
  expect(words()).toBe('one two')
  expect(badge()?.textContent).toBe('Stash1')
})

it('leaves Save to the rest of the page', async () => {
  await render()
  await type('one')
  const other = document.querySelector('#other') as Element
  expect((await save(other)).defaultPrevented).toBe(false)
  expect(words()).toBe('one')
  // The caret is nowhere: the composer used last.
  Object.assign(Element.prototype, { checkVisibility: () => true })
  await save(document.body)
  expect(words()).toBe('')
})

it('does not stash a message of the queue', async () => {
  const queuedForEdit = [{ id: 'q', text: 'waits', attachments: [] }]
  await render({ queuedForEdit, onEditQueued: vi.fn() })
  await press('ArrowUp')
  await save()
  expect(words()).toBe('waits')
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'queue',
  )
})

it('empties no draft once its composer is gone', async () => {
  await render()
  await type('one')
  await act(async () => {
    field().dispatchEvent(
      new KeyboardEvent('keydown', { key: 's', ctrlKey: true, bubbles: true }),
    )
    root.unmount()
  })
  await settle()
  expect(await storedCount()).toBe(1)
  expect(onTextChange).not.toHaveBeenCalledWith('')
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
