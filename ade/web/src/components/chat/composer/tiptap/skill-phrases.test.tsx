// @vitest-environment jsdom
import { closeHistory, redo, undo } from '@tiptap/pm/history'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { SkillEntry } from '@/lib/backend/directory-prompts'
import { chatSkills } from '@/lib/chat-skills'
import { attachToComposer, insertIntoComposer } from '@/lib/composer-insert'
import { holdComposerPlace, type PlacedWords } from '@/lib/composer-place'
import {
  refreshSkillPhrases,
  resetSkillPhrasesForTests,
  saveSkillPhrasesOn,
} from '@/lib/skill-phrase-source'
import type { QueuedForEdit } from '../../queue-history'
import { RichComposerFromProps } from './like-classic/props.fixture'
import { litPhrases } from './skill-phrases'

/** "babysit this PR", in the editor the chat really mounts. */

const call = vi.hoisted(() => vi.fn())
const listed = vi.hoisted(() => vi.fn())
const read = vi.hoisted(() => vi.fn())
vi.mock('@/lib/backend/directory-prompts', async (original) => ({
  ...(await original<object>()),
  listSkills: listed,
  getSkill: read,
}))
vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<object>()),
  getIiiClient: async () => ({ call }),
}))

const row = (id: string, over: Partial<SkillEntry>): SkillEntry => ({
  id,
  title: id,
  description: `What ${id} does`,
  modified_at: '',
  disable_model_invocation: false,
  phrases_by: 'person',
  source: { kind: 'global' },
  ...over,
})
const SKILLS = [
  row('babysit-pr', { phrases: ['babysit', 'keep an eye on'] }),
  row('kit-polish', {
    phrases: ['polish'],
    phrases_by: 'skill',
    source: { kind: 'kit', kit: 'k/x' },
  }),
  row('copied', { phrases: ['tidy up'], phrases_by: 'skill' }),
  row('ship-a', { phrases: ['ship it'] }),
  row('ship-b', { phrases: ['ship it'] }),
  row('watch-zh', { phrases: ['盯着'] }),
  row('silent', {}),
]

/** A chat in whose project these skills are off. */
const without = (...names: string[]) =>
  chatSkills({
    chatId: 'phrases',
    project: {
      skills: Object.fromEntries(names.map((name) => [name, false])),
      servers: {},
    },
    general: { skills: {}, servers: {} },
    write: () => {},
  })

type Props = Parameters<typeof RichComposerFromProps>[0]
let root: Root
const onSubmit = vi.fn()

beforeEach(async () => {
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
  for (const prototype of [Range.prototype, Element.prototype]) {
    Object.assign(prototype, {
      getClientRects: () => [new DOMRect()],
      getBoundingClientRect: () => new DOMRect(),
    })
  }
  Object.assign(document, { elementFromPoint: () => null })
  localStorage.clear()
  resetSkillPhrasesForTests()
  onSubmit.mockReset()
  call.mockReset()
  call.mockRejectedValue(new Error('no engine in tests'))
  listed.mockReset()
  listed.mockResolvedValue(SKILLS)
  await refreshSkillPhrases()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const render = (props: Partial<Props> = {}) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <RichComposerFromProps
          model="made-up::model"
          modelOptions={[]}
          permissionMode="manual"
          thinkingLevel="default"
          onModelChange={vi.fn()}
          onThinkingLevelChange={vi.fn()}
          onPermissionModeChange={vi.fn()}
          onSubmit={onSubmit}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
const again = async (props: Partial<Props> = {}) => {
  await act(async () => root.unmount())
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await render(props)
}
const field = () => document.querySelector<HTMLElement>('.composer-rich')!
const editor = () =>
  (field() as unknown as { editor: import('@tiptap/core').Editor }).editor
const type = (text: string) =>
  act(async () => {
    editor().view.focus()
    for (const char of text) {
      editor().view.dispatch(editor().state.tr.insertText(char))
    }
  })
const press = async (key: string) => {
  const event = new KeyboardEvent('keydown', {
    key,
    bubbles: true,
    cancelable: true,
  })
  await act(async () => void field().dispatchEvent(event))
  return event
}
const paste = (text: string) =>
  act(async () => {
    const event = Object.assign(
      new Event('paste', { bubbles: true, cancelable: true }),
      {
        clipboardData: {
          files: [],
          getData: (kind: string) => (kind === 'text/plain' ? text : ''),
        },
      },
    )
    field().dispatchEvent(event)
  })
/** Dictated at the caret, as the voice worker does it. `heard`: null when the
 *  page doesn't say that it was. */
const say = async (text: string, heard: string | null = text) => {
  const got: PlacedWords[] = []
  await act(async () => {
    holdComposerPlace(field())?.insert(text, {
      ...(heard === null ? {} : { heard }),
      placed: (words) => got.push(words),
    })
  })
  return got[0]
}
/** "As I said it", or back. */
const swap = async (words: PlacedWords, text: string) => {
  await act(async () => void words.replace(text))
  expect(words.text()).toBe(text)
}
const send = async () => {
  await act(async () =>
    document.querySelector<HTMLElement>('[aria-label="send message"]')?.click(),
  )
  return onSubmit.mock.lastCall?.[0]
}
/** The lit words, `?` behind an offer. */
const lit = () =>
  litPhrases(editor().state).map(
    ({ from, to, going }) =>
      editor().state.doc.textBetween(from, to, ' ') + (going.length ? '' : '?'),
  )
const replaceAll = (text: string) => {
  const { tr, schema, doc } = editor().state
  const line = schema.nodes.paragraph.create(null, schema.text(text))
  editor().view.dispatch(tr.replaceWith(0, doc.content.size, line))
}
const caretTo = (pos: number) =>
  act(async () => void editor().commands.setTextSelection(pos))
const selectAll = () => act(async () => void editor().commands.selectAll())
const emptyDraft = () =>
  act(async () => {
    editor().commands.selectAll()
    editor().commands.deleteSelection()
  })
const back = () =>
  act(async () => void undo(editor().state, editor().view.dispatch))
const forth = () =>
  act(async () => void redo(editor().state, editor().view.dispatch))
const card = () => document.querySelector('[data-skill-phrase-card]')
const cardButton = (name: string) =>
  [...(card()?.querySelectorAll('button') ?? [])].find(
    (button) => button.textContent === name,
  )

it('lights up what is typed, and takes the skill along', async () => {
  await render()
  await type('babysit this PR')
  expect(lit()).toEqual(['babysit'])
  expect(field().querySelector('.composer-phrase')?.textContent).toBe('babysit')
  expect(await send()).toEqual({
    text: 'babysit this PR',
    skills: ['babysit-pr'],
    attachments: [],
  })
  // The next message starts anew.
  await type('and this')
  expect(await send()).toEqual({ text: 'and this', attachments: [] })
})

// Prevents: a skill from a cloned repository is in every message.
it('only offers a phrase of somebody else, until Tab takes it', async () => {
  await render()
  await type('polish')
  expect(lit()).toEqual(['polish?'])
  expect(field().querySelector('.composer-phrase')).toBeNull()
  expect((await press('Tab')).defaultPrevented).toBe(true)
  expect(lit()).toEqual(['polish'])
  await type(' it')
  expect((await send()).skills).toEqual(['kit-polish'])
  await type('polish it')
  expect((await send()).skills).toBeUndefined()
})

// Prevents: a skill somebody else wrote starts by itself, because its file was
// copied into the person's own folder.
it('only offers what a file in the person’s own folder says', async () => {
  await render()
  await type('tidy up, then babysit it')
  expect(lit()).toEqual(['tidy up?', 'babysit'])
  expect((await send()).skills).toEqual(['babysit-pr'])
})

// Prevents: an offer taken in words that are gone holds for the next message.
it('starts over once the draft was emptied, or written over', async () => {
  await render()
  await type('polish')
  await press('Tab')
  await emptyDraft()
  await type('polish')
  expect(lit()).toEqual(['polish?'])
  await back()
  await back()
  expect(lit()).toEqual(['polish'])
  await selectAll()
  await type('polish')
  expect(lit()).toEqual(['polish?'])
  await emptyDraft()
  await type('babysit')
  await press('Escape')
  await emptyDraft()
  await type('babysit')
  expect(lit()).toEqual(['babysit'])
})

// Prevents: a phrase of a skill that is off in the project lights up, and the
// one other skill with the same phrase is held for a choice between two.
it('is dark for a skill that is off, also when it goes off meanwhile', async () => {
  await render({ chatSkills: without('ship-b') })
  await type('babysit this and ship it now')
  expect(lit()).toEqual(['babysit', 'ship it'])
  await render({ chatSkills: without('ship-b', 'Babysit-PR') })
  expect(lit()).toEqual(['ship it'])
  expect((await send())?.skills).toEqual(['ship-a'])
})

describe('Escape', () => {
  it('takes it back at the words, and nothing else happens', async () => {
    const stop = vi.fn()
    window.addEventListener('keydown', stop)
    await render()
    await type('babysit')
    const pressed = await press('Escape')
    window.removeEventListener('keydown', stop)
    expect(pressed.defaultPrevented).toBe(true)
    expect(lit()).toEqual([])
    // Everywhere in this message, for every phrase of the skill.
    await type(' it and keep an eye on it')
    expect(lit()).toEqual([])
    expect((await send()).skills).toBeUndefined()
    await type('babysit it')
    expect(lit()).toEqual(['babysit'])
  })

  it('is the chat’s in an offer nobody took', async () => {
    await render()
    await type('polish')
    expect((await press('Escape')).defaultPrevented).toBe(false)
  })

  it('is said to a screen reader', async () => {
    await render()
    const said = () => document.querySelector('[role="status"]')?.textContent
    await type('babysit')
    expect(said()).toContain('Uses the skill babysit-pr')
    await press('Escape')
    expect(said()).toBe('Not this time: babysit-pr.')
  })

  it('is the chat’s when the caret is elsewhere', async () => {
    await render()
    await type('babysit this')
    expect((await press('Escape')).defaultPrevented).toBe(false)
    expect(lit()).toEqual(['babysit'])
  })

  it('is taken back by an undo', async () => {
    await render()
    await type('babysit')
    await press('Escape')
    expect(lit()).toEqual([])
    await act(async () => void undo(editor().state, editor().view.dispatch))
    expect(editor().getText()).toBe('babysit')
    expect(lit()).toEqual(['babysit'])
  })
})

describe('words that are not the person’s', () => {
  it('stay dark when they were pasted, also with words around them', async () => {
    await render()
    await paste('please babysit this and keep an eye on it')
    expect(lit()).toEqual([])
    await type(' babysit')
    expect(lit()).toEqual(['babysit'])
    // Written into the middle of it.
    await caretTo(8)
    await type('keep an eye on, ')
    expect(lit()).toEqual(['keep an eye on', 'babysit'])
  })

  // Prevents: half a pasted word and half a typed one start a skill.
  it('stay dark when a word is only partly typed', async () => {
    await render()
    await paste('baby')
    await type('sit it')
    expect(lit()).toEqual([])
  })

  // Prevents: a paste over the person's words counts as theirs where it begins
  // or ends like them.
  it.each([
    ['babysit foo', 'babysit all of them'],
    ['please babysit', 'now babysit'],
    ['babysit', 'babysit'],
  ])('stay dark when they replace "%s"', async (typed, pasted) => {
    await render()
    await type(typed)
    await selectAll()
    await paste(pasted)
    expect(editor().getText()).toBe(pasted)
    expect(lit()).toEqual([])
    await back()
    expect(lit()).toEqual(['babysit'])
  })

  // Prevents: the same with a selection that ends in a list, where the editor
  // replaces what stands around the words too.
  it('stay dark when they replace a line and part of a list', async () => {
    await render()
    await type('babysit foo')
    await act(async () => {
      const { tr, schema, doc } = editor().state
      const { bulletList, listItem, paragraph } = schema.nodes
      const line = paragraph.create(null, schema.text('one'))
      const list = bulletList.create(null, listItem.create(null, line))
      editor().view.dispatch(tr.insert(doc.content.size, list))
      const { size } = editor().state.doc.content
      editor().commands.setTextSelection({ from: 1, to: size - 4 })
    })
    expect(lit()).toEqual(['babysit'])
    await paste('babysit all of them')
    expect(editor().getText()).toContain('babysit all of them')
    expect(lit()).toEqual([])
  })

  // Prevents: a paste makes the typed word behind it dark, as both begin alike.
  it('leave the typed ones behind them alone', async () => {
    await render()
    await type('babysit this')
    await caretTo(1)
    await paste('before lunch: ')
    expect(editor().getText()).toBe('before lunch: babysit this')
    expect(lit()).toEqual(['babysit'])
  })

  // Prevents: a pasted phrase of two characters lights up after a redo.
  it('stay dark after an undo and a redo, however short', async () => {
    await render()
    await paste('盯着')
    await back()
    expect(editor().getText()).toBe('')
    await act(async () => void redo(editor().state, editor().view.dispatch))
    expect(editor().getText()).toBe('盯着')
    expect(lit()).toEqual([])
    await emptyDraft()
    await type('盯着')
    expect(lit()).toEqual(['盯着'])
  })

  // Prevents: in a long edit the history forgets its start, and an undo makes a
  // paste the person's own.
  it('stay dark after more edits than the history holds', async () => {
    await render()
    const edits = (count: number) =>
      act(async () => {
        for (let i = 0; i < count; i += 1) {
          editor().view.dispatch(
            closeHistory(editor().state.tr.insertText('.')),
          )
        }
      })
    await edits(110)
    await paste(' babysit this')
    await edits(20)
    for (let i = 0; i < 20; i += 1) await back()
    expect(editor().getText().endsWith('. babysit this')).toBe(true)
    expect(lit()).toEqual([])
  })

  it('stay dark when an undo brings them back', async () => {
    await render()
    await paste('babysit this')
    await act(async () => {
      editor().commands.selectAll()
      editor().commands.deleteSelection()
    })
    await act(async () => void undo(editor().state, editor().view.dispatch))
    expect(editor().getText()).toBe('babysit this')
    expect(lit()).toEqual([])
  })

  // Prevents: an undo makes words of a draft nobody knows the person's own.
  it.each([
    [
      'deleted',
      'babysit this',
      (): void => void editor().commands.deleteSelection(),
    ],
    ['rewritten', 'babysit this', () => replaceAll('(babysit this)')],
  ])('stay dark when they were %s and come back', async (_, words, change) => {
    await render({ initialText: words })
    await act(async () => {
      editor().commands.selectAll()
      change()
    })
    await act(async () => void undo(editor().state, editor().view.dispatch))
    expect(editor().getText()).toBe(words)
    expect(lit()).toEqual([])
  })

  it('stay dark with typed words in their middle, after an undo too', async () => {
    await render()
    await paste('please babysit this')
    await caretTo(8)
    await type('really ')
    await act(async () => {
      editor().commands.selectAll()
      editor().commands.deleteSelection()
    })
    await act(async () => void undo(editor().state, editor().view.dispatch))
    expect(editor().getText()).toBe('please really babysit this')
    expect(lit()).toEqual([])
  })

  it('do not make the person’s own dark: a tiny paste, words dragged along', async () => {
    await render()
    await paste('it')
    await act(async () => {
      editor().commands.selectAll()
      editor().commands.deleteSelection()
    })
    await type('babysit it')
    await act(async () => {
      editor().commands.selectAll()
      editor().commands.deleteSelection()
    })
    await act(async () => void undo(editor().state, editor().view.dispatch))
    expect(lit()).toEqual(['babysit'])
    // "babysit" dragged behind "it".
    await act(async () => {
      const { tr, schema } = editor().state
      tr.delete(1, 9).insert(3, schema.text(' babysit'))
      editor().view.dispatch(tr.setMeta('uiEvent', 'drop'))
    })
    expect(editor().getText()).toBe('it babysit')
    expect(lit()).toEqual(['babysit'])
  })

  it('stay dark when another page puts them in', async () => {
    await render()
    await act(async () => insertIntoComposer('babysit this'))
    expect(editor().getText()).toContain('babysit this')
    expect(lit()).toEqual([])
  })

  it('and a quoted line or code never count', async () => {
    await render()
    const set = (html: string) =>
      act(async () => void editor().commands.setContent(html))
    await set('<p>babysit</p>')
    expect(lit()).toEqual(['babysit'])
    await set('<blockquote><p>babysit</p></blockquote>')
    expect(editor().getHTML()).toContain('<blockquote')
    expect(lit()).toEqual([])
    await set('<pre><code>babysit</code></pre>')
    expect(editor().getText()).toBe('babysit')
    expect(lit()).toEqual([])
    await act(async () => void editor().commands.clearContent())
    await type('see `babysit` and "babysit" here')
    expect(lit()).toEqual([])
  })
})

describe('dictated words', () => {
  // Prevents: dictation comes in as a paste does, and starts no skill.
  it('light up like typed ones, and take the skill along', async () => {
    await render()
    await say('Baby sit this PR')
    expect(lit()).toEqual(['Baby sit'])
    expect((await send()).skills).toEqual(['babysit-pr'])
  })

  // Prevents: somebody else's skill starts because its phrase was spoken.
  it('only offer what a skill’s own file says', async () => {
    await render()
    await say('polish')
    expect(lit()).toEqual(['polish?'])
    await press('Tab')
    expect((await send()).skills).toEqual(['kit-polish'])
  })

  // Prevents: the clean-up writes a phrase nobody said, and a skill starts.
  it('stay dark when nobody said them, after an undo and redo too', async () => {
    await render()
    await say('babysit this', 'maybe sit with this')
    expect(lit()).toEqual([])
    await back()
    expect(editor().getText()).toBe('')
    await forth()
    expect(editor().getText()).toBe('babysit this')
    expect(lit()).toEqual([])
  })

  // Prevents: any page that writes at the caret can start a skill.
  it('stay dark from a page that doesn’t say it was dictation', async () => {
    await render()
    await say('babysit this', null)
    expect(editor().getText()).toBe('babysit this')
    expect(lit()).toEqual([])
  })

  // Prevents: words beside the caret that begin or end alike blur the place.
  it('light up in the middle of typed ones, which stay as they are', async () => {
    await render()
    await type('babysit branch, baby sit')
    await caretTo(9)
    await say('baby sit the ')
    expect(editor().getText()).toBe('babysit baby sit the branch, baby sit')
    expect(lit()).toEqual(['babysit', 'baby sit'])
  })

  // Prevents: dictating into a paste gives all of it to the person, or none.
  it('light up in the middle of pasted ones, which stay dark', async () => {
    await render()
    await paste('babysit one two')
    await caretTo(12)
    await say(' keep an eye on ')
    expect(lit()).toEqual(['keep an eye on'])
  })

  // Prevents: the words that were there decide about those in their place.
  it('light up in place of selected words', async () => {
    await render()
    await type('see baby')
    await act(
      async () => void editor().commands.setTextSelection({ from: 5, to: 9 }),
    )
    await say('babysit')
    expect(editor().getText()).toBe('see babysit')
    expect(lit()).toEqual(['babysit'])
    await back()
    expect(editor().getText()).toBe('see baby')
    await forth()
    expect(lit()).toEqual(['babysit'])
  })

  // Prevents: the lines of a dictation are read as a draft, and lose their owner.
  it('light up in several lines', async () => {
    await render()
    await say('First this.\nThen baby sit it.')
    expect(lit()).toEqual(['baby sit'])
  })

  // Prevents: lines put into a numbered list make the typed items below dark.
  it('leave the items below them alone', async () => {
    await render()
    await act(async () => {
      const { tr, schema, doc } = editor().state
      const { orderedList, listItem, paragraph } = schema.nodes
      const items = ['one', 'babysit'].map((words, i) =>
        listItem.create(
          { marker: `${i + 1}.` },
          paragraph.create(null, schema.text(words)),
        ),
      )
      const list = orderedList.create(null, items)
      editor().view.dispatch(tr.replaceWith(0, doc.content.size, list))
    })
    expect(lit()).toEqual(['babysit'])
    await caretTo(6)
    await say(' and\nkeep an eye on it')
    expect(editor().state.doc.firstChild?.childCount).toBe(3)
    expect(lit()).toEqual(['keep an eye on', 'babysit'])
  })

  // Prevents: the second dictation is measured by what was heard in the first.
  it('are each held to what was heard of them', async () => {
    await render()
    await say('baby sit this, ')
    await say('babysit that, ', 'maybe sit with that')
    expect(lit()).toEqual(['baby sit'])
    await say('keep an ')
    await say('eye on it')
    expect(lit()).toEqual(['baby sit', 'keep an eye on'])
  })

  // Prevents: a word the recogniser got wrong can't be put right.
  it.each([
    ['letter by letter', 9, 10, 'e'],
    ['by the browser’s spelling help', 9, 12, 'eye'],
  ])('count as typed once they are put right %s', async (_, from, to, by) => {
    await render()
    await say('keep an aye on it')
    expect(lit()).toEqual([])
    await act(async () =>
      editor().view.dispatch(editor().state.tr.insertText(by, from, to)),
    )
    expect(editor().getText()).toBe('keep an eye on it')
    expect(lit()).toEqual(['keep an eye on'])
  })

  // Prevents: a word typed beside a dictated one makes that one typed: a phrase
  // nobody said lights up, and one that was said goes dark.
  it.each([
    ['in front', 1, 'now ', 'now babysit this', 'now baby sit this'],
    ['behind', 0, ' now', 'babysit this now', 'baby sit this now'],
  ])('stay what they are with a word typed %s', async (_, at, by, ...is) => {
    const put = async (text: string, heard: string) => {
      await say(text, heard)
      if (at) await caretTo(at)
      await type(by)
      return lit()
    }
    await render()
    expect(await put('babysit this', 'maybe sit with this')).toEqual([])
    expect(editor().getText()).toBe(is[0])
    await emptyDraft()
    expect(await put('baby sit this', 'baby sit this')).toEqual(['baby sit'])
    expect(editor().getText()).toBe(is[1])
  })

  // Prevents: the same slip at the end of a word: a phrase nobody said lights
  // up, and one that was said goes dark.
  it.each([
    ['last', 0, 't'],
    ['first', 1, 'b'],
  ])('are dictated again with their %s letter', async (_, at, letter) => {
    const slip = async (text: string, heard: string) => {
      await say(text, heard)
      const from = at || editor().state.doc.content.size - 2
      await act(async () =>
        editor().view.dispatch(editor().state.tr.delete(from, from + 1)),
      )
      if (at) await caretTo(at)
      await type(letter)
      expect(editor().getText()).toBe(text)
      return lit()
    }
    await render()
    expect(await slip('babysit', 'maybe sit')).toEqual([])
    await emptyDraft()
    expect(await slip('baby sit', 'baby sit')).toEqual(['baby sit'])
  })

  // Prevents: a slip of the finger that is put right makes the word typed.
  it('are typed only while a letter of theirs is another one', async () => {
    await render()
    await say('go babysit', 'go maybe sit')
    await type('s')
    expect(lit()).toEqual(['babysits'])
    const drop = (from: number) =>
      act(async () =>
        editor().view.dispatch(editor().state.tr.delete(from, from + 1)),
      )
    await drop(11)
    expect(lit()).toEqual([])
    await caretTo(8)
    await type('x')
    await drop(8)
    // Joined to the word before it, and parted again.
    await drop(3)
    await caretTo(3)
    await type(' ')
    expect(editor().getText()).toBe('go babysit')
    expect(lit()).toEqual([])
  })

  // Prevents: a phrase nobody said lights up once its words are moved.
  it('stay what they are when they are dragged along', async () => {
    await render()
    await say('it babysit', 'it maybe sit')
    await act(async () => {
      const { tr, schema } = editor().state
      tr.delete(3, 11).insert(1, schema.text('babysit '))
      editor().view.dispatch(tr.setMeta('uiEvent', 'drop'))
    })
    expect(editor().getText()).toBe('babysit it')
    expect(lit()).toEqual([])
  })

  describe('"As I said it"', () => {
    // Prevents: the other wording comes in as a paste, and the skill is lost.
    it('light up in either wording, after an undo and redo too', async () => {
      await render()
      const words = await say('Babysit this PR.', 'baby sit this peer')
      expect(lit()).toEqual(['Babysit'])
      await swap(words, 'baby sit this peer')
      expect(lit()).toEqual(['baby sit'])
      await back()
      expect(editor().getText()).toBe('Babysit this PR.')
      expect(lit()).toEqual(['Babysit'])
      await forth()
      expect(lit()).toEqual(['baby sit'])
    })

    // Prevents: there and back, the clean-up's phrase counts as said.
    it('stay dark there and back when nobody said them', async () => {
      await render()
      const words = await say('babysit this', 'maybe sit with this')
      await swap(words, 'maybe sit with this')
      await swap(words, 'babysit this')
      expect(lit()).toEqual([])
    })

    // Prevents: a skill the person took back comes again with the wording.
    it('keep what the person took back', async () => {
      await render()
      const words = await say('babysit this', 'baby sit this')
      await caretTo(8)
      await press('Escape')
      expect(lit()).toEqual([])
      await swap(words, 'baby sit this')
      expect(lit()).toEqual([])
      expect((await send()).skills).toBeUndefined()
    })
  })

  // Prevents: a look at another chat makes a phrase nobody said the person's.
  it('are as they were after a look at another chat', async () => {
    await render()
    await say('baby sit this, ')
    await say('keep an eye on it', 'keep a nylon it')
    expect(lit()).toEqual(['baby sit'])
    const text = editor().getText()
    await again({ initialText: 'another draft' })
    await again({ initialText: text })
    expect(lit()).toEqual(['baby sit'])
  })
})

describe('a draft that comes back', () => {
  it('is dark when nobody knows how it was written', async () => {
    await render({ initialText: 'babysit this' })
    expect(lit()).toEqual([])
    await type(', babysit')
    expect(lit()).toEqual(['babysit'])
  })

  it('is as it was after a look at another chat', async () => {
    await render()
    await paste('babysit this ')
    await type('and keep an eye on that, polish')
    await press('Tab')
    expect(lit()).toEqual(['keep an eye on', 'polish'])
    const text = editor().getText()
    await again({ initialText: 'another draft' })
    await again({ initialText: text })
    expect(lit()).toEqual(['keep an eye on', 'polish'])
  })

  // Prevents: a file in the draft costs it its phrases, because a saved draft
  // opens with its files first.
  it('is as it was with a file in it, which then stands first', async () => {
    await render({ sessionId: 'a', composerId: 'a' })
    await paste('babysit this ')
    await type('polish and keep an eye on it')
    await caretTo(20)
    await press('Tab')
    expect(lit()).toEqual(['polish', 'keep an eye on'])
    await caretTo(editor().state.doc.content.size - 1)
    const file = new File(['x'], 'plan.txt', { type: 'text/plain' })
    await act(async () => {
      attachToComposer([file], 'a')
      await new Promise((resolve) => setTimeout(resolve, 20))
    })
    expect(field().textContent).toContain('plan.txt')
    const text = editor().getText().trim()
    await again({ sessionId: 'b' })
    await again({
      sessionId: 'a',
      initialText: text,
      initialAttachments: [
        { id: 'f1', name: 'plan.txt', size: 1, type: 'text/plain' },
      ],
    })
    expect(lit()).toEqual(['polish', 'keep an eye on'])
  })

  // Prevents: the same words typed in one chat light up a paste in another.
  it('belongs to its chat', async () => {
    await render({ sessionId: 'a' })
    await paste('babysit this')
    await again({ sessionId: 'b' })
    await type('babysit this')
    expect(lit()).toEqual(['babysit'])
    await again({ sessionId: 'a', initialText: 'babysit this' })
    expect(lit()).toEqual([])
    await again({ sessionId: 'b', initialText: 'babysit this' })
    expect(lit()).toEqual(['babysit'])
  })

  it('after it was sent and refused is as it was', async () => {
    await render()
    await type(' babysit and polish')
    await press('Tab')
    await type(' it ')
    expect((await send()).skills).toEqual(['babysit-pr', 'kit-polish'])
    await again({ initialText: 'babysit and polish it' })
    expect(lit()).toEqual(['babysit', 'polish'])
  })

  describe('from the queue', () => {
    const onEditQueued = vi.fn()
    const onReleaseQueued = vi.fn()
    const open = async (text: string, skills?: string[]) => {
      onEditQueued.mockReset()
      onReleaseQueued.mockReset()
      const waiting: QueuedForEdit = { id: 'q1', text, attachments: [], skills }
      await render({
        queuedForEdit: [waiting],
        onEditQueued,
        onReserveQueued: async () => true,
        onReleaseQueued,
        onAbandonQueued: vi.fn(),
        onBrowseChange: vi.fn(),
      })
      await press('ArrowUp')
      expect(editor().getText()).toBe(text)
    }

    it('takes along what it was sent with', async () => {
      await open('babysit this, polish that', ['babysit-pr', 'kit-polish'])
      expect(lit()).toEqual(['babysit', 'polish'])
      await press('ArrowDown')
      expect(onReleaseQueued).toHaveBeenCalledWith('q1')
    })

    // Prevents: a dictated message is changed while it waits, and loses its skill.
    it('takes along what was dictated', async () => {
      await open('baby sit this', ['babysit-pr'])
      expect(lit()).toEqual(['baby sit'])
      await press('Enter')
      expect(onEditQueued.mock.lastCall?.[1].skills).toEqual(['babysit-pr'])
    })

    // Prevents: a phrase nobody said, or one that was taken back, comes along
    // because the message was opened before the list of skills was there.
    it.each([
      ['babysit this', [], []],
      ['baby sit this', ['babysit-pr'], ['baby sit']],
    ])('waits for the list with %s', async (text, skills, is) => {
      resetSkillPhrasesForTests()
      let arrive = (_: SkillEntry[]) => {}
      listed.mockReturnValue(new Promise((resolve) => (arrive = resolve)))
      await open(text, skills)
      expect(lit()).toEqual([])
      await act(async () => arrive(SKILLS))
      expect(lit()).toEqual(is)
      await caretTo(text.length + 1)
      await press('ArrowDown')
      expect(onReleaseQueued).toHaveBeenCalledWith('q1')
    })

    // Prevents: a waiting message is sent again before the list of skills is
    // there, and goes without the skill it had.
    it('keeps its skills until the list is there', async () => {
      resetSkillPhrasesForTests()
      listed.mockReturnValue(new Promise(() => {}))
      await open('babysit this', ['babysit-pr'])
      await type(' today')
      await press('Enter')
      expect(onEditQueued.mock.lastCall?.[1]).toMatchObject({
        text: 'babysit this today',
        skills: ['babysit-pr'],
      })
    })

    // Prevents: a skill nobody sees goes along though its words were deleted.
    it.each([
      ['the list is there', () => {}],
      ['the phrases are on', () => saveSkillPhrasesOn(false)],
    ])('drops a skill with its words before %s', async (_, set) => {
      resetSkillPhrasesForTests()
      listed.mockReturnValue(new Promise(() => {}))
      set()
      await open('Fix it, babysit this', ['babysit-pr'])
      await act(async () => {
        editor().view.dispatch(editor().state.tr.delete(7, 21))
      })
      await press('Enter')
      expect(onEditQueued.mock.lastCall?.[1].skills).toBeUndefined()
    })

    // Prevents: a skill stays although its words were gone before the list came.
    it('drops a skill with its words, also before the list', async () => {
      resetSkillPhrasesForTests()
      let arrive = (_: SkillEntry[]) => {}
      listed.mockReturnValue(new Promise((resolve) => (arrive = resolve)))
      await open('Fix it, babysit this', ['babysit-pr'])
      await act(async () => {
        editor().view.dispatch(editor().state.tr.delete(7, 21))
      })
      await act(async () => arrive(SKILLS))
      expect(lit()).toEqual([])
      await press('Enter')
      expect(onEditQueued.mock.lastCall?.[1].skills).toBeUndefined()
    })

    it('still has out what was taken back before', async () => {
      await open('babysit this')
      expect(lit()).toEqual([])
      await press('Enter')
      expect(onEditQueued.mock.lastCall?.[1].skills).toBeUndefined()
    })

    // Prevents: Escape in a waiting message, and the skill runs all the same.
    it('is changed once a skill is taken back', async () => {
      await open('babysit this', ['babysit-pr'])
      await caretTo(8)
      await press('Escape')
      expect(lit()).toEqual([])
      await caretTo(13)
      await press('ArrowDown')
      expect(onReleaseQueued).not.toHaveBeenCalled()
      await press('Enter')
      expect(onEditQueued.mock.lastCall?.[0]).toBe('q1')
      expect(onEditQueued.mock.lastCall?.[1].skills).toBeUndefined()
    })
  })
})

// Prevents: a skill runs that nobody saw, because the list came after Enter.
it('sends what waited only with the skills that were lit at the key', async () => {
  resetSkillPhrasesForTests()
  let arrive = (_: SkillEntry[]) => {}
  listed.mockReturnValue(new Promise((resolve) => (arrive = resolve)))
  await render({ submitBlocked: true, holdSubmit: true })
  await type('babysit this')
  expect(lit()).toEqual([])
  await press('Enter')
  await act(async () => arrive(SKILLS))
  expect(lit()).toEqual(['babysit'])
  await render({ submitBlocked: false, holdSubmit: false })
  expect(onSubmit.mock.lastCall?.[0]).toEqual({
    text: 'babysit this',
    attachments: [],
  })
  await render({ submitBlocked: true, holdSubmit: true })
  await type('babysit this')
  await press('Enter')
  await render({ submitBlocked: false, holdSubmit: false })
  expect(onSubmit.mock.lastCall?.[0].skills).toEqual(['babysit-pr'])
})

it('counts only words that are lit on the page', async () => {
  await render()
  await type('babysit this')
  // As while an IME writes the word: ProseMirror draws nothing in it.
  field()
    .querySelector('.composer-phrase')
    ?.removeAttribute('data-skill-phrase')
  expect((await send()).skills).toBeUndefined()
})

describe('a draft that starts with a slash', () => {
  const draft = async (text: string) => {
    await act(async () => void editor().commands.clearContent())
    await type(text)
    // Typed at once, no menu opens; the lists are read as the box is entered.
    await act(async () => void (await new Promise((r) => setTimeout(r, 0))))
    return lit()
  }
  const standup = {
    functions: [
      {
        function_id: 'kanban::command::standup',
        worker_name: 'kanban',
        metadata: { command: { name: 'standup', description: 'x' } },
      },
    ],
  }
  const side = {
    command: '/side',
    description: 'x',
    text: true,
    yields: true,
  }

  // Prevents: a phrase lights up in words that go to no agent, and nothing runs.
  it('lights nothing while nobody knows whose command it is', async () => {
    let answer = (_: unknown) => {}
    call.mockImplementation(async (id: string) => {
      if (id !== 'engine::functions::list') throw new Error('not here')
      return new Promise((resolve) => {
        answer = resolve
      })
    })
    await render()
    expect(await draft('/compact and babysit the summary')).toEqual([])
    expect(await draft('babysit this, not /compact')).toEqual(['babysit'])
    // A skill picked from the menu is a chip, and the rest is a message.
    expect(await draft('/skill:other babysit this')).toEqual(['babysit'])
    expect(await draft(' /plan babysit this')).toEqual([])
    await act(async () => answer(standup))
    // Nobody has it: it goes out as text.
    expect(lit()).toEqual(['babysit'])
  })

  // Prevents: "/goal babysit this PR" goes out without the skill.
  it('lights up where the words go to iii', async () => {
    call.mockResolvedValue(standup)
    await render({ slashCommands: [side] })
    expect(await draft('/goal babysit this PR')).toEqual(['babysit'])
    const sent = await send()
    expect(sent.text).toBe('/goal babysit this PR')
    expect(sent.skills).toEqual(['babysit-pr'])
    expect(await draft('/usr/bin is gone, babysit it')).toEqual(['babysit'])
    expect(await draft('/standup babysit this')).toEqual([])
    expect(await draft('/kanban:standup babysit this')).toEqual([])
    expect(await draft('/side babysit this')).toEqual([])
    expect(await draft('/compact and babysit this')).toEqual([])
  })

  it('lights up in a command of the agent’s own', async () => {
    let commands = [{ name: 'review' }]
    call.mockImplementation(async (id: string) =>
      id === 'engine::functions::list' ? standup : { commands },
    )
    await render({ harness: 'one', slashCommands: [side] })
    expect(await draft('/review babysit this')).toEqual(['babysit'])
    expect(await draft('/Review babysit this')).toEqual(['babysit'])
    expect(await draft('/standup babysit this')).toEqual([])
    expect(await draft('/side babysit this')).toEqual([])
    // The page's gives way to it.
    commands = [{ name: 'side' }, { name: 'standup' }]
    await render({ harness: 'two', slashCommands: [side] })
    expect(await draft('/side babysit this')).toEqual(['babysit'])
    expect(await draft('/standup babysit this')).toEqual(['babysit'])
    expect(await draft('/kanban:standup babysit this')).toEqual([])
  })
})

it('leaves out a skill that is in the message already', async () => {
  await render()
  await type('/skill:babysit-pr ')
  await type('babysit this')
  expect(lit()).toEqual([])
})

describe('the card', () => {
  const tap = async (words: string) => {
    const target = [...field().querySelectorAll('[data-skill-phrase]')].find(
      (element) => element.textContent === words,
    )
    await act(async () => {
      target?.dispatchEvent(new MouseEvent('click', { bubbles: true }))
      await new Promise((resolve) => setTimeout(resolve, 20))
    })
  }

  it('says which skill it is, and takes it back', async () => {
    await render()
    await type('babysit this')
    await tap('babysit')
    expect(card()?.textContent).toContain('What babysit-pr does')
    expect(card()?.textContent).toContain(
      'From your skills folder · your phrase',
    )
    await act(async () => cardButton('Not this time')?.click())
    expect(lit()).toEqual([])
    expect(editor().getText()).toBe('babysit this')
  })

  it('stays closed when the same place has new words', async () => {
    await render()
    await type('babysit this')
    await tap('babysit')
    expect(card()).not.toBeNull()
    await send()
    await type('babysit next')
    expect(lit()).toEqual(['babysit'])
    expect(card()).toBeNull()
  })

  it('opens the skill’s file, or says that there is none', async () => {
    const onOpenFileMention = vi.fn()
    await render({ onOpenFileMention })
    await type('babysit this')
    await tap('babysit')
    const view = () => act(async () => cardButton('View instructions')?.click())
    read.mockRejectedValueOnce(new Error('timeout'))
    await view()
    expect(card()?.textContent).toContain('could not be looked up')
    read.mockResolvedValueOnce({ id: 'babysit-pr' })
    await view()
    expect(card()?.textContent).toContain('Its file could not be found.')
    read.mockResolvedValueOnce({ path: '/made/up/babysit-pr/SKILL.md' })
    await view()
    expect(read.mock.lastCall?.[1]).toBe('babysit-pr')
    expect(onOpenFileMention).toHaveBeenCalledExactlyOnceWith({
      path: '/made/up/babysit-pr/SKILL.md',
    })
    expect(card()).toBeNull()
    expect(lit()).toEqual(['babysit'])
    expect(document.activeElement).toBe(field())
  })

  // Prevents: a slow answer that opens the file beside another chat.
  it('opens nothing once its message box is gone', async () => {
    const onOpenFileMention = vi.fn()
    await render({ onOpenFileMention })
    await type('babysit this')
    await tap('babysit')
    let answer = (_: object) => {}
    read.mockReturnValueOnce(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    await act(async () => cardButton('View instructions')?.click())
    await again()
    await act(async () => answer({ path: '/made/up/babysit-pr/SKILL.md' }))
    expect(onOpenFileMention).not.toHaveBeenCalled()
  })

  // Prevents: a wrong guess between two skills.
  it('asks which of two skills is meant', async () => {
    await render()
    await type('ship it')
    expect(lit()).toEqual(['ship it?'])
    await tap('ship it')
    const picks = [...(card()?.querySelectorAll('button') ?? [])].filter(
      (button) => button.textContent === 'Use this one',
    )
    expect(picks).toHaveLength(2)
    await act(async () => picks[1].click())
    expect((await send()).skills).toEqual(['ship-b'])
  })
})

it('goes through several skills with Tab, and then on', async () => {
  await render()
  await type('ship it')
  const going = () => litPhrases(editor().state)[0].going
  await press('Tab')
  expect(going()).toEqual(['ship-a'])
  expect((await press('Tab')).defaultPrevented).toBe(true)
  expect(going()).toEqual(['ship-b'])
  expect((await press('Tab')).defaultPrevented).toBe(false)
  expect((await send()).skills).toEqual(['ship-b'])
  // Words that are sure leave Tab alone.
  await type('babysit')
  expect((await press('Tab')).defaultPrevented).toBe(false)
})

// Prevents: switched off in one tab, it goes on in the others.
it('follows the switch in another tab', async () => {
  await render()
  await type('babysit this')
  const elsewhere = (off: boolean) =>
    act(async () => {
      const key = 'iii-skill-phrases-off'
      if (off) localStorage.setItem(key, '1')
      else localStorage.removeItem(key)
      window.dispatchEvent(new StorageEvent('storage', { key }))
    })
  await elsewhere(true)
  expect(lit()).toEqual([])
  await elsewhere(false)
  expect(lit()).toEqual(['babysit'])
})

it('does nothing when it is switched off, or the list is not there', async () => {
  await render()
  await type('babysit this')
  await act(async () => saveSkillPhrasesOn(false))
  expect(lit()).toEqual([])
  expect((await send()).skills).toBeUndefined()
  await type('babysit this')
  await act(async () => saveSkillPhrasesOn(true))
  expect(lit()).toEqual(['babysit'])

  resetSkillPhrasesForTests()
  listed.mockRejectedValue(new Error('down'))
  await again()
  await type('babysit this')
  expect(lit()).toEqual([])
  expect((await send()).text).toBe('babysit this')
})
