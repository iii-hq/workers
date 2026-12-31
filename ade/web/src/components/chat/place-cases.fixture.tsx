import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { insertIntoComposer } from '@/lib/composer-insert'
import {
  type ComposerPlace,
  connectStoredDrafts,
  holdComposerPlace,
  type PlacedWords,
} from '@/lib/composer-place'
import type { Attachment } from '@/types/chat'
import type { Composer as ComposerType } from './Composer'

/** What a test does to the editor itself, which only its own library can. */
export interface EditorDriver {
  /** Counted in letters: a new line and a chip are one each. */
  select(dom: HTMLElement, from: number, to?: number): void
  selection(dom: HTMLElement): [number, number]
  type(dom: HTMLElement, text: string): void
  undo(dom: HTMLElement): void
  redo(dom: HTMLElement): void
  selectAll(dom: HTMLElement): void
  /** As a press on it does. */
  selectChip(dom: HTMLElement): void
  /** `see [chip] now` once ` it` was said with the chip selected, and `!` typed. */
  saidOnChip: string
  /** Nest the list item the caret is in, where the box has that. */
  nest?(dom: HTMLElement): void
  /** Make what is selected bold, where the box has that. */
  bold?(dom: HTMLElement): void
}

/** The caret on the page moves, and the editor doesn't hear of it. */
function moveUnheard(dom: HTMLElement, to: number): void {
  const deaf = (event: Event) => event.stopImmediatePropagation()
  window.addEventListener('selectionchange', deaf, true)
  const text = document
    .createTreeWalker(dom, NodeFilter.SHOW_TEXT)
    .nextNode() as Text
  getSelection()?.collapse(text, to)
  setTimeout(
    () => window.removeEventListener('selectionchange', deaf, true),
    10,
  )
}

type Props = React.ComponentProps<typeof ComposerType>

const plan: Attachment = {
  id: 'a1',
  name: 'plan.txt',
  type: 'text/plain',
  size: 1,
}

/** The cases of a place in the draft, for any editor: no language, no browser. */
export function describePlaces(
  Composer: typeof ComposerType,
  driver: EditorDriver,
): void {
  let root: Root
  const drafts = new Map<string, string>()
  const chipPlaces = new Map<string, ReadonlyMap<string, number>>()
  const onSubmit = vi.fn()
  let off: () => void

  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    onSubmit.mockReset()
    drafts.clear()
    chipPlaces.clear()
    root = createRoot(document.body.appendChild(document.createElement('div')))
    off = connectStoredDrafts({
      text: (id) => drafts.get(id) ?? null,
      places: (id) => chipPlaces.get(id),
      write: (id, text, places) => {
        drafts.set(id, text)
        if (places) chipPlaces.set(id, places)
      },
    })
  })
  afterEach(async () => {
    await act(async () => root.unmount())
    off()
    document.body.innerHTML = ''
    vi.unstubAllGlobals()
  })

  const chat = (id: string, props: Partial<Props> = {}) => (
    <div key={id} data-chat={id}>
      <Composer
        model="openai::gpt-6-astra"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={onSubmit}
        sessionId={id}
        composerId={`box-${id}`}
        initialText={drafts.get(id) || undefined}
        onTextChange={(text) => drafts.set(id, text)}
        {...props}
      />
    </div>
  )
  const show = (...chats: React.ReactNode[]) =>
    act(async () => root.render(chats))
  const open = async (text: string, props?: Partial<Props>) => {
    drafts.set('one', text)
    await show(chat('one', props))
  }
  const box = (id = 'one') =>
    document.querySelector<HTMLElement>(
      `[data-chat="${id}"] [contenteditable="true"]`,
    ) as HTMLElement
  // Turns of the event loop, not time: a step sets off an effect, which hands
  // the words over a turn later, and the editor's update comes after that.
  const later = async () => {
    for (let turn = 0; turn < 4; turn += 1) {
      await new Promise((resolve) => setTimeout(resolve))
    }
  }
  const run = (what: () => void) =>
    act(async () => {
      what()
      await later()
    })
  const press = (key: string) =>
    box().dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
    )
  const select = (from: number, to = from, id = 'one') =>
    run(() => driver.select(box(id), from, to))
  const type = (text: string, id = 'one') =>
    run(() => driver.type(box(id), text))
  const hold = async (near?: Element): Promise<ComposerPlace> => {
    let place: ComposerPlace | null = null
    await run(() => {
      place = holdComposerPlace(near)
    })
    if (!place) throw new Error('no place')
    return place
  }
  const put = async (place: ComposerPlace, text: string) => {
    let done = false
    await run(() => {
      done = place.insert(text, { heard: text })
    })
    return done
  }
  const draft = (id = 'one') => drafts.get(id)
  const lettersNow = async () => {
    const place = await hold()
    const { before, after } = place.around()
    await run(() => place.release())
    return before + after
  }
  /** The caret right before `word`: an editor may show Markdown as letters. */
  const caretBefore = async (word: string) => {
    // Twice: what is shown can depend on where the caret is.
    for (let turn = 0; turn < 2; turn += 1) {
      await select((await lettersNow()).indexOf(word))
    }
  }

  describe('where it goes', () => {
    it('where the person sees the caret, when the editor missed that it moved', async () => {
      await open('Check now, please')
      await select(17)
      await run(() => moveUnheard(box(), 6))
      expect(driver.selection(box())).toEqual([17, 17])
      const place = await hold()
      expect(place.around().before).toBe('Check ')
      await put(place, 'it ')
      expect(draft()).toBe('Check it now, please')
      await type('all ')
      expect(draft()).toBe('Check it all now, please')
    })

    it('where the person sees the caret, when a press took the focus and the editor missed that it moved', async () => {
      await open('Check now, please')
      await select(17)
      const mic = document.body.appendChild(document.createElement('button'))
      await run(() => {
        moveUnheard(box(), 6)
        mic.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }))
        // jsdom takes the caret along to the button; a browser leaves it.
        const caret = getSelection()?.getRangeAt(0).cloneRange() as Range
        mic.focus()
        getSelection()?.removeAllRanges()
        getSelection()?.addRange(caret)
      })
      expect(document.activeElement).toBe(mic)
      const place = await hold()
      await put(place, 'it ')
      expect(draft()).toBe('Check it now, please')
    })

    it('leaves the caret where the person just put it, also when the editor missed that', async () => {
      await open('Check now, please')
      await select(6)
      const place = await hold()
      await run(() => moveUnheard(box(), 17))
      expect(driver.selection(box())).toEqual([6, 6])
      await put(place, 'it ')
      expect(draft()).toBe('Check it now, please')
      expect(driver.selection(box())).toEqual([20, 20])
    })

    it('into the sentence, with the caret behind it', async () => {
      await open('Check now')
      await select(6)
      const place = await hold()
      expect(place.around()).toEqual({
        before: 'Check ',
        after: 'now',
        code: false,
      })
      expect(await put(place, 'the log ')).toBe(true)
      expect(draft()).toBe('Check the log now')
      expect(driver.selection(box())).toEqual([14, 14])
    })

    it('in place of what was selected', async () => {
      await open('Check the disk now')
      await select(6, 14)
      expect(await put(await hold(), 'a log')).toBe(true)
      expect(draft()).toBe('Check a log now')
    })

    it('behind a draft that is selected whole', async () => {
      await open('Check the disk')
      await select(0, 14)
      const place = await hold()
      expect(place.around().before).toBe('Check the disk')
      await put(place, ' now')
      expect(draft()).toBe('Check the disk now')
    })

    it('into its own line', async () => {
      await open('one\n\nthree')
      await select(4)
      const place = await hold()
      expect(place.around()).toMatchObject({
        before: 'one\n',
        after: '\nthree',
      })
      await put(place, 'two')
      expect(draft()).toBe('one\ntwo\nthree')
    })

    it('several paragraphs stay paragraphs', async () => {
      await open('AB')
      await select(1)
      await put(await hold(), 'one\ntwo')
      expect(draft()).toBe('Aone\ntwoB')
    })

    it('at the end of a box nobody was in, and into an empty one', async () => {
      await open('Check')
      await put(await hold(), ' the log')
      expect(draft()).toBe('Check the log')
      await show(chat('two'))
      await run(() => box('two').focus())
      await put(await hold(), 'first')
      await put(await hold(), ' second')
      expect(draft('two')).toBe('first second')
    })

    it('leaves the caret to who moved it after a select-all', async () => {
      await open('Check the disk')
      await select(0, 14)
      const place = await hold()
      await select(5)
      await put(place, ' now')
      expect(draft()).toBe('Check the disk now')
      expect(driver.selection(box())).toEqual([5, 5])
    })

    it('keeps typing in the line after a select-all of nothing', async () => {
      await open('')
      await run(() => driver.selectAll(box()))
      await put(await hold(), 'words')
      await type('!')
      expect(draft()).toBe('words!')
    })

    it('into the box beside the button, not the one used last', async () => {
      drafts.set('one', 'left ')
      drafts.set('two', 'right ')
      await show(chat('one'), chat('two'))
      await run(() => box('two').focus())
      const button = document.querySelector('[data-chat="one"] button')
      await put(await hold(button as Element), 'here')
      expect([draft('one'), draft('two')]).toEqual(['left here', 'right '])
    })
  })

  // As the chat draws them: the side chat inside the main one's pane, and
  // closed to what pages write.
  describe('a side chat beside its chat', () => {
    const both = async () => {
      drafts.set('one', 'main ')
      drafts.set('side', 'aside ')
      await show(
        <section key="pane">
          {chat('one')}
          <aside>{chat('side', { externalInput: false })}</aside>
        </section>,
      )
      // The main one was used last.
      await select(5)
    }
    const drawn = () => [draft('one'), draft('side')]

    it('gets what is said into its own mic', async () => {
      await both()
      const mic = document.querySelector('aside button') as Element
      await run(() => (document.activeElement as HTMLElement).blur())
      await put(await hold(mic), 'here')
      expect(drawn()).toEqual(['main ', 'aside here'])
      expect(box('side').contains(document.activeElement)).toBe(true)
    })

    it('gets what is said while the caret is in it', async () => {
      await both()
      await select(6, 6, 'side')
      await put(await hold(), 'here')
      expect(drawn()).toEqual(['main ', 'aside here'])
    })

    it('gets what is said by key after it was used last', async () => {
      await both()
      await select(6, 6, 'side')
      await run(() => (document.activeElement as HTMLElement).blur())
      await put(await hold(), 'here')
      expect(drawn()).toEqual(['main ', 'aside here'])
    })

    it('leaves the main one its own', async () => {
      await both()
      const mic = document.querySelector('[data-chat="one"] button') as Element
      await put(await hold(mic), 'here')
      expect(drawn()).toEqual(['main here', 'aside '])
    })

    it('gets nothing a page writes', async () => {
      await both()
      await run(() => box('side').focus())
      await run(() => insertIntoComposer('From a page'))
      expect(draft('side')).toBe('aside ')
      expect(draft('one')).toContain('From a page')
    })
  })

  describe('while the person goes on', () => {
    it('moves along with what is typed before it', async () => {
      await open('Check now')
      await select(6)
      const place = await hold()
      await select(0)
      await type('Please ')
      await put(place, 'the log ')
      expect(draft()).toBe('Please Check the log now')
      // The caret stays with what they type.
      expect(driver.selection(box())).toEqual([7, 7])
    })

    it('goes behind what is typed right there', async () => {
      await open('Check now')
      await select(6)
      const place = await hold()
      await type('here ')
      await put(place, 'the log ')
      expect(draft()).toBe('Check here the log now')
    })

    // The first letter typed is the one behind the place: letters alone don't
    // tell which of the two is new.
    it.each([
      ['Check now', 5, ' it', 'Check itX now'],
      ['Check now', 6, 'not ', 'Check not Xnow'],
      ['aaa', 1, 'aa', 'aaaXaa'],
    ])('%j at %i, typed %j', async (text, at, typed, after) => {
      await open(text)
      await select(at)
      const place = await hold()
      for (const letter of typed) await type(letter)
      await put(place, 'X')
      expect(draft()).toBe(after)
    })

    it('goes behind what a page put into an empty box', async () => {
      await open('')
      const place = await hold()
      await run(() =>
        insertIntoComposer('From a page', { composerId: 'box-one' }),
      )
      expect(place.around().before).toBe('From a page')
      await put(place, ' and words')
      expect(draft()).toBe('From a page and words')
    })

    it('replaces no selection that lost a sign somebody typed', async () => {
      await open('call my_file now')
      await select(5, 12)
      const place = await hold()
      await select(7, 8)
      await run(() => driver.type(box(), ''))
      await select(0)
      const left = draft()
      expect(left).toBe('call myfile now')
      await put(place, 'X')
      expect(draft()).toBe('call myfileX now')
    })

    it('replaces a selected bold word, also when its marks are hidden by then', async () => {
      await open('Check **disk** now')
      const at = (await lettersNow()).indexOf('disk')
      await select(at, at + 4)
      const place = await hold()
      await select(2)
      await put(place, 'log')
      expect(draft()?.replaceAll('*', '')).toBe('Check log now')
    })

    it('replaces no selection that was changed', async () => {
      await open('Check the disk now')
      await select(6, 14)
      const place = await hold()
      await type('my files')
      await put(place, ' today')
      expect(draft()).toBe('Check my files today now')
    })

    it('stays where a deleted sentence was', async () => {
      await open('One. Two. Three.')
      await select(7)
      const place = await hold()
      await select(5, 10)
      await type('X')
      await put(place, ' new ')
      expect(draft()).toBe('One. X new Three.')
    })

    it('becomes the next draft once the message is sent', async () => {
      await open('Check now')
      await select(6)
      const place = await hold()
      await run(() =>
        document
          .querySelector<HTMLElement>('[aria-label="send message"]')
          ?.click(),
      )
      expect(onSubmit).toHaveBeenCalledOnce()
      await put(place, 'the log')
      expect(draft()).toBe('the log')
    })

    it('leaves the caret in another field', async () => {
      await open('Check ')
      const place = await hold()
      const search = document.body.appendChild(document.createElement('input'))
      search.focus()
      await put(place, 'the log')
      expect(draft()).toBe('Check the log')
      expect(document.activeElement).toBe(search)
    })

    it('changes nothing when it is given up', async () => {
      await open('Check the disk')
      await select(6, 9)
      const place = await hold()
      await run(() => place.release())
      expect(await put(place, 'x')).toBe(false)
      expect(draft()).toBe('Check the disk')
      expect(driver.selection(box())).toEqual([6, 9])
    })

    it('goes in once', async () => {
      await open('')
      const place = await hold()
      expect(await put(place, 'one')).toBe(true)
      expect(await put(place, 'one')).toBe(false)
      expect(draft()).toBe('one')
    })
  })

  describe('when its chat is not on screen', () => {
    it('goes into the stored draft, at its place', async () => {
      await open('- Check now\n- then `x`')
      await select(6)
      const place = await hold()
      await show(chat('two'))
      expect(place.around()).toMatchObject({ before: '- Check ', code: false })
      expect(await put(place, 'the log ')).toBe(true)
      expect(draft()).toBe('- Check the log now\n- then `x`')
      expect(box('two').textContent).toBe('')
    })

    it('in place of what was selected', async () => {
      await open('Check the disk now')
      await select(6, 14)
      const place = await hold()
      await show(chat('two'))
      await put(place, 'a log')
      expect(draft()).toBe('Check a log now')
    })

    it('is taken over by the next editor of the chat', async () => {
      await open('- Check now\n- then `x`')
      await select(6)
      const place = await hold()
      await show(chat('two'))
      await show(chat('one'))
      await put(place, 'the log ')
      expect(draft()).toBe('- Check the log now\n- then `x`')
      expect(box().textContent).toContain('Check the log now')
    })

    describe('and its draft is another one by then', () => {
      const back = async (
        text: string,
        from: number,
        to: number,
        now: string,
      ) => {
        await open(text)
        await select(from, to)
        const place = await hold()
        await show(chat('two'))
        drafts.set('one', now)
        await show(chat('one'))
        await put(place, 'X')
        return draft()
      }

      it.each([
        [6, 14, 'Check X now'],
        [6, 6, 'Check Xthe disk now'],
      ])(
        'finds the place (%i to %i) behind text put in front',
        async (from, to, after) => {
          const lead = 'Restart the server first\n\n'
          const now = `${lead}Check the disk now`
          expect(await back('Check the disk now', from, to, now)).toBe(
            lead + after,
          )
        },
      )

      it.each([
        ['the log', 4, 7, 'Restart the logger first'],
        ['Hi', 2, 2, 'Hidden files are shown'],
        ['the log', 4, 7, 'I read the log today'],
      ])(
        'takes no part of another sentence for it (%j)',
        async (text, from, to, now) => {
          expect(await back(text, from, to, now)).toBe(`${now}X`)
        },
      )

      it('replaces nothing in one it does not know', async () => {
        const now = 'Please do not forget: Friday'
        expect(await back('Check the disk now', 6, 14, now)).toBe(`${now}X`)
      })

      it('spares the other box of the same chat', async () => {
        drafts.set('one', 'Check the disk now')
        const [a, b] = ['a', 'b'].map((key) => (
          <div key={key} data-chat={key}>
            {chat('one', {
              composerId: key,
              initialText:
                key === 'a' ? 'Check the disk now' : 'Please do not forget',
            })}
          </div>
        ))
        await show(a, b)
        await select(6, 14, 'a')
        const place = await hold(box('a'))
        await show(b)
        await put(place, 'X')
        expect(box('b').textContent).toBe('Please do not forgetX')
      })
    })

    it.each([
      ['an empty code block', '```\n```', '', 'npm test', '```\nnpm test\n```'],
      ['inline code', '`npm test`', 'est', 'QQ', '`npm tQQest`'],
      ['a list', '- Check now', 'now', 'one\ntwo ', '- Check one\n- two now'],
      [
        'a numbered list',
        '1. Check now',
        'now',
        'one\ntwo ',
        '1. Check one\n2. two now',
      ],
    ])('writes into %s', async (_name, text, word, words, after) => {
      await open(text)
      await caretBefore(word)
      const place = await hold()
      await show(chat('two'))
      await put(place, words)
      expect(draft()).toBe(after)
    })

    it('writes into a numbered list and counts on behind it', async () => {
      await open('1. Check now\n2. b\n3. c')
      await caretBefore('now')
      const place = await hold()
      await show(chat('two'))
      await put(place, 'one\ntwo\n\nthree ')
      expect(draft()).toBe('1. Check one\n2. two\n3. three now\n4. b\n5. c')
    })

    it('stays in the item from its second line', async () => {
      drafts.set('one', '- a\n  b')
      await open('- a\n  b')
      const place = await hold()
      await show(chat('two'))
      await put(place, ' c\nd')
      expect(draft()).toBe('- a\n  b c\n  d')
    })

    it('keeps what stands behind a letter that could be its own mark', async () => {
      await open('Check now \uE001 and keep this')
      await caretBefore('now')
      const place = await hold()
      await show(chat('two'))
      await put(place, 'the log ')
      expect(draft()).toBe('Check the log now \uE001 and keep this')
    })

    it.each([
      // Today's box opens the text before its files, which then lead.
      ...(driver.nest ? [['in front of', 0] as const] : []),
      ['behind', 1] as const,
    ])('writes %s a file, on its side', async (_name, at) => {
      const files = { initialAttachments: [plan] }
      drafts.set('one', 'see now')
      await show(chat('one', files))
      await select(at)
      const place = await hold()
      await show(chat('two'))
      await show(chat('one', files))
      await put(place, 'X')
      const shown = box().textContent ?? ''
      expect(shown.indexOf('X') < shown.indexOf('plan.txt')).toBe(at === 0)
      expect(draft()?.replace(/\s/g, '')).toBe('Xseenow')
    })

    it('moves the files behind it along', async () => {
      drafts.set('one', 'Check now see ')
      await show(chat('one', { initialAttachments: [{ ...plan, offset: 14 }] }))
      chipPlaces.set('one', new Map([['a1', 14]]))
      await select(6)
      const place = await hold()
      await show(chat('two'))
      await put(place, 'the log ')
      expect(draft()).toBe('Check the log now see ')
      expect(chipPlaces.get('one')?.get('a1')).toBe(22)
    })

    it('keeps a file behind the place that is right behind it', async () => {
      drafts.set('one', 'see now')
      await show(chat('one', { initialAttachments: [{ ...plan, offset: 4 }] }))
      chipPlaces.set('one', new Map([['a1', 4]]))
      await select(4)
      const place = await hold()
      await show(chat('two'))
      await put(place, 'this ')
      expect(draft()).toBe('see this now')
      expect(chipPlaces.get('one')?.get('a1')).toBe(9)
    })

    it('finds the place behind a file that leads the draft', async () => {
      const files = { initialAttachments: [plan] }
      drafts.set('one', 'see now')
      await show(chat('one', files))
      await select(1)
      const place = await hold()
      await show(chat('two'))
      await show(chat('one', files))
      await put(place, 'X')
      expect(box().textContent).toMatch(/plan\.txt.*X\s*see now/)
      expect(draft()?.replace(/\s/g, '')).toBe('Xseenow')
    })

    it('says so when the chat is gone', async () => {
      await open('Check ')
      const place = await hold()
      await show(chat('two'))
      drafts.delete('one')
      expect(await put(place, 'the log')).toBe(false)
      expect(drafts.has('one')).toBe(false)
    })
  })

  describe('chips, lists and code', () => {
    it('beside a file', async () => {
      drafts.set('one', 'see  now')
      await show(chat('one', { initialAttachments: [{ ...plan, offset: 4 }] }))
      await select(5)
      const place = await hold()
      expect(place.around()).toMatchObject({
        before: 'see \uFFFC',
        after: ' now',
      })
      await put(place, ' it')
      expect(draft()).toBe('see  it now')
    })

    it.runIf(driver.bold).each([
      // The caret is behind the last word: styled ones hide their marks then.
      ['in styled words', '**see  now** a', 6, ' it', '**see  it now** a'],
      ['before styled words', '**now** a', 0, 'it ', 'it **now** a'],
    ])(
      'goes behind a selected file %s',
      async (_, text, offset, said, left) => {
        drafts.set('one', text)
        await show(chat('one', { initialAttachments: [{ ...plan, offset }] }))
        await run(() => driver.selectChip(box()))
        await put(await hold(), said)
        expect(draft()).toBe(left)
        expect((await hold()).around().before).toMatch(
          new RegExp(`\uFFFC${said}$`),
        )
      },
    )

    it('leaves a file alone that is selected', async () => {
      drafts.set('one', 'see  now')
      await show(chat('one', { initialAttachments: [{ ...plan, offset: 4 }] }))
      await run(() => driver.selectChip(box()))
      const selected = driver.selection(box())
      const place = await hold()
      // Until words come nothing has happened.
      expect(driver.selection(box())).toEqual(selected)
      await put(place, ' it')
      await type('!')
      expect(draft()).toBe(driver.saidOnChip)
      const { before, after } = (await hold()).around()
      expect(before + after).toContain('\uFFFC')
    })

    it('stays in its list item', async () => {
      await open('- one\n- two')
      await select(3)
      await put(await hold(), ' more')
      expect(draft()).toBe('- one more\n- two')
    })

    it('several lines stay in the list', async () => {
      await open('- Check now\n- two')
      await select(6)
      await put(await hold(), 'one\ntwo ')
      expect(draft()).toBe('- Check one\n- two now\n- two')
      await run(() => driver.undo(box()))
      expect(draft()).toBe('- Check now\n- two')
    })

    it('stays in its quote, and out of what is behind it', async () => {
      await open('> Check\n\nafter it')
      await caretBefore('after it')
      await select((await lettersNow()).indexOf('Check') + 5)
      await put(await hold(), ' the log.\nAnd the disk.')
      expect(draft()?.replace(/\n>\n/, '\n')).toBe(
        '> Check the log.\n> And the disk.\n\nafter it',
      )
    })

    it('counts on in a numbered list', async () => {
      await open('1. Check now\n2. b')
      await caretBefore('now')
      await put(await hold(), 'one\ntwo\nthree ')
      expect(draft()).toBe('1. Check one\n2. two\n3. three now\n4. b')
      await run(() => driver.undo(box()))
      expect(draft()).toBe('1. Check now\n2. b')
    })

    it('stays in an inner list over an empty line', async () => {
      await open('- a\n  - bb\n- d')
      await select((await lettersNow()).indexOf('bb') + 2)
      await put(await hold(), ' one\n\ntwo')
      expect(draft()).toBe('- a\n  - bb one\n  - two\n- d')
    })

    it('stays in inline code', async () => {
      await open('`npm test`')
      await caretBefore('test')
      await put(await hold(), 'run ')
      expect(draft()).toBe('`npm run test`')
    })

    it('into code as it is', async () => {
      await open('```\nab\n```')
      await select(1)
      const place = await hold()
      expect(place.around().code).toBe(true)
      await put(place, '# x')
      expect(draft()).toBe('```\na# xb\n```')
    })
  })

  describe('undo', () => {
    it('takes the whole of it back, and nothing else', async () => {
      await open('Check the disk now')
      await select(18)
      await type('!')
      await select(6, 14)
      const place = await hold()
      await put(place, 'a log')
      await type('s')
      expect(draft()).toBe('Check a logs now!')
      await run(() => driver.undo(box()))
      expect(draft()).toBe('Check a log now!')
      await run(() => driver.undo(box()))
      expect(draft()).toBe('Check the disk now!')
    })
  })

  describe.runIf(driver.nest)('an item that is nested meanwhile', () => {
    const items = [
      ['its own', '- one\n- check now\n- three', 'now', 'check'],
      ['another one', '- aa\n- cc\n  second line\n- bbbb', 'bb', 'cc'],
      ['beside bold words', '- one\n- check **this** now\n- b', 'now', 'his'],
      ['at the start of a line', '- one\n- check now', 'check', 'now'],
      ['behind an empty item', '- one\n- \n- check now', 'now', 'check'],
      ['beside a sign somebody typed', '- aa\n- my_file here', 'file', 'here'],
      ['between signs somebody typed', '- aa\n- 2 * 3 is', '3', 'is'],
    ] as const
    const moves = [
      ['nest'],
      ['nest', 'undo'],
      ['nest', 'undo', 'redo'],
    ] as const
    it.each(
      items.flatMap((item) => moves.map((steps) => [...item, steps] as const)),
    )(
      'keeps the place: %s (%s, %s, %s, %j)',
      async (_name, text, word, item, steps) => {
        const plain = (each?: string) => each?.replace(/[*\s]/g, '')
        const want = plain(text.replace(word, `X${word}`))
        await open(text)
        await caretBefore(word)
        const place = await hold()
        await caretBefore(item)
        for (const step of steps) {
          await run(() => driver[step]?.(box()))
        }
        await put(place, 'X')
        expect(plain(draft())).toBe(want)
      },
    )

    it('keeps the place in an item that begins with a file, and loses a space', async () => {
      const text = '- one\n- check now'
      drafts.set('one', text)
      const at = text.indexOf('check')
      await show(chat('one', { initialAttachments: [{ ...plan, offset: at }] }))
      // As a file put in by hand has it, and the nested item doesn't.
      await caretBefore('check')
      await type(' ')
      await caretBefore('now')
      const place = await hold()
      await caretBefore('check')
      await run(() => driver.nest?.(box()))
      await put(place, 'X')
      expect(draft()?.replace(/\s/g, '')).toBe('-one-checkXnow')
      expect(box().textContent).toMatch(/plan\.txt\s*check\s*X\s*now/)
    })
  })

  describe('a queued message in the box', () => {
    const queued = [{ id: 'q1', text: 'queued text', attachments: [] }]
    const editing = {
      queuedForEdit: queued,
      onEditQueued: vi.fn(),
      onReserveQueued: async () => true,
      onReleaseQueued: vi.fn(),
    }

    it('waits for the draft and spares the message', async () => {
      await open('', editing)
      const place = await hold()
      await show(
        chat('one', { ...editing, editQueuedRequest: { id: 'q1', nonce: 1 } }),
      )
      await run(() => {})
      expect(box().textContent).toBe('queued text')
      expect(place.around()).toEqual({ before: '', after: '', code: false })
      expect(await put(place, 'the log')).toBe(true)
      expect(box().textContent).toBe('queued text')
      // It went to the agent: the box is the draft's again.
      await show(chat('one', { ...editing, queuedForEdit: [] }))
      await run(() => {})
      expect(box().textContent).toBe('the log')
      expect(draft()).toBe('the log')
    })

    it.each([false, true])(
      'goes to the draft of a chat opened again meanwhile (begun in the message: %s)',
      async (inMessage) => {
        await open('', editing)
        const early = inMessage ? null : await hold()
        await show(
          chat('one', {
            ...editing,
            editQueuedRequest: { id: 'q1', nonce: 1 },
          }),
        )
        await run(() => {})
        const place = early ?? (await hold())
        await show(chat('two'))
        await show(chat('one'))
        expect(await put(place, 'the log')).toBe(true)
        expect(draft()).toBe('the log')
      },
    )

    it('gets the words once the edited message is saved', async () => {
      await open('', editing)
      const place = await hold()
      await show(
        chat('one', { ...editing, editQueuedRequest: { id: 'q1', nonce: 1 } }),
      )
      await run(() => {})
      expect(box().textContent).toBe('queued text')
      await type(' more')
      expect(await put(place, 'the log')).toBe(true)
      expect(box().textContent).toBe('queued text more')
      await run(() => press('Enter'))
      await run(() => {})
      expect(editing.onEditQueued).toHaveBeenCalled()
      expect([draft(), box().textContent]).toEqual(['the log', 'the log'])
    })

    it('gets the words once the person goes back to the draft', async () => {
      await open('', editing)
      const place = await hold()
      await show(
        chat('one', { ...editing, editQueuedRequest: { id: 'q1', nonce: 1 } }),
      )
      await run(() => {})
      expect(box().textContent).toBe('queued text')
      expect(await put(place, 'the log')).toBe(true)
      await run(() => press('ArrowDown'))
      await run(() => {})
      expect([draft(), box().textContent]).toEqual(['the log', 'the log'])
    })

    const waitingIn = async (id: string, text: string, heard = text) => {
      const place = await hold(
        document.querySelector(`[data-chat="${id}"]`) ?? undefined,
      )
      return () => run(() => void place.insert(text, { heard, lost }))
    }
    const lost = vi.fn()

    it('goes to the other box of the chat when its own is closed', async () => {
      lost.mockReset()
      const twice = (edits: boolean) =>
        ['a', 'b'].map((key) => (
          <div key={key} data-chat={key}>
            {chat('one', {
              composerId: key,
              ...(key === 'a' ? editing : {}),
              ...(key === 'a' && edits
                ? { editQueuedRequest: { id: 'q1', nonce: 1 } }
                : {}),
            })}
          </div>
        ))
      await show(...twice(false))
      const say = await waitingIn('a', 'the log')
      await show(...twice(true))
      await run(() => {})
      expect(box('a').textContent).toBe('queued text')
      await say()
      await show(twice(true)[1])
      await run(() => {})
      expect(box('b').textContent).toBe('the log')
      await select(7, 7, 'b')
      await type('!', 'b')
      expect(draft()).toBe('the log!')
      expect(lost).not.toHaveBeenCalled()
    })

    it('goes to the box that takes the place of its own', async () => {
      lost.mockReset()
      const generation = (key: number, more: Partial<Props>) => (
        <div key={key}>{chat('one', more)}</div>
      )
      await show(generation(1, editing))
      const say = await waitingIn('one', 'the log')
      await show(
        generation(1, {
          ...editing,
          editQueuedRequest: { id: 'q1', nonce: 1 },
        }),
      )
      await run(() => {})
      await say()
      await show(generation(2, {}))
      await run(() => {})
      expect([draft(), box().textContent]).toEqual(['the log', 'the log'])
      expect(lost).not.toHaveBeenCalled()
    })

    it('keeps two that waited apart', async () => {
      await open('', editing)
      const [first, second] = [await hold(), await hold()]
      await show(
        chat('one', { ...editing, editQueuedRequest: { id: 'q1', nonce: 1 } }),
      )
      await run(() => {})
      await put(first, 'First one.')
      await put(second, 'Second one.')
      await show(chat('one', { ...editing, queuedForEdit: [] }))
      await run(() => {})
      expect(draft()?.split(' ').sort()).toEqual(
        ['First', 'Second', 'one.', 'one.'].sort(),
      )
    })

    it('swaps the second of two that waited, and the gap stays', async () => {
      await open('', editing)
      const places = [await hold(), await hold()]
      await show(
        chat('one', { ...editing, editQueuedRequest: { id: 'q1', nonce: 1 } }),
      )
      await run(() => {})
      const got: PlacedWords[] = []
      for (const [i, text] of ['First one.', 'Second one.'].entries()) {
        await run(() => {
          places[i].insert(text, { placed: (words) => got.push(words) })
        })
      }
      await show(chat('one', { ...editing, queuedForEdit: [] }))
      await run(() => {})
      expect(got.map((words) => words.text())).toEqual([
        'First one.',
        'Second one.',
      ])
      await run(() => void got[1].replace('uh second one'))
      expect(got[1].text()).toBe('uh second one')
      expect(draft()?.split(' ')).toHaveLength(5)
    })

    it('goes into the message that was being edited', async () => {
      await open('', editing)
      await show(
        chat('one', { ...editing, editQueuedRequest: { id: 'q1', nonce: 1 } }),
      )
      await run(() => {})
      await select(6)
      await put(await hold(), ' good')
      expect(box().textContent).toBe('queued good text')
      expect(draft()).toBe('')
    })
  })

  describe('as I said it: the words that were put in', () => {
    const dictate = async (text: string, id?: string) => {
      const place = await hold(
        id
          ? (document.querySelector(`[data-chat="${id}"]`) ?? undefined)
          : undefined,
      )
      const got: PlacedWords[] = []
      await run(() => {
        place.insert(text, { heard: text, placed: (words) => got.push(words) })
      })
      expect(got).toHaveLength(1)
      return got[0]
    }
    const swap = async (words: PlacedWords, text: string) => {
      let done = false
      await run(() => {
        done = words.replace(text)
      })
      return done
    }

    it('swaps them and back, among the same words', async () => {
      await open('the log, and the log')
      await select(8)
      const words = await dictate(' the log')
      expect(words.element()).toBe(box())
      expect(await swap(words, ' uh the log')).toBe(true)
      expect(draft()).toBe('the log, uh the log and the log')
      expect(words.text()).toBe(' uh the log')
      expect(await swap(words, ' the log')).toBe(true)
      expect(draft()).toBe('the log, the log and the log')
    })

    it('one undo brings the other wording back, and it can be swapped again', async () => {
      await open('Check now')
      await select(6)
      const words = await dictate('the log ')
      await swap(words, 'uh the log ')
      await run(() => driver.undo(box()))
      expect(draft()).toBe('Check the log now')
      expect(words.text()).toBe('the log ')
      await swap(words, 'uh the log ')
      expect(draft()).toBe('Check uh the log now')
    })

    it('stays while more is typed around them, with the caret behind', async () => {
      await open('')
      await select(0)
      const words = await dictate('The log.')
      await type(' And more')
      expect(words.text()).toBe('The log.')
      await swap(words, 'uh the log')
      expect(draft()).toBe('uh the log And more')
      await type('!')
      expect(draft()).toBe('uh the log And more!')
      await select(0)
      await type('So: ')
      expect(words.text()).toBe('uh the log')
    })

    it('the caret right behind them stays there', async () => {
      await open('Check now')
      await select(6)
      const words = await dictate('the log ')
      await swap(words, 'uh the log ')
      await type('X')
      expect(draft()).toBe('Check uh the log Xnow')
    })

    it('is over once they are changed, cleared or undone', async () => {
      await open('Check now')
      await select(6)
      const words = await dictate('the log ')
      await select(8)
      await type('X')
      expect(words.text()).toBeNull()
      expect(await swap(words, 'no')).toBe(false)
      expect(draft()).toBe('Check thXe log now')

      await open('Check now')
      await select(6)
      const undone = await dictate('a log ')
      await run(() => driver.undo(box()))
      expect(undone.text()).toBeNull()
    })

    it('a list: back to the sentence it was, and to the list again', async () => {
      for (const before of ['', 'Buy this\n\n']) {
        await show()
        await open(before)
        await select((await lettersNow()).length)
        const list = '- milk\n- bread'
        const words = await dictate(list)
        const tidied = draft()
        expect(tidied).toContain(list)
        expect(words.text()).toBe(list)
        await swap(words, 'uh milk and bread')
        expect(draft()).toBe(`${before}uh milk and bread`)
        await swap(words, list)
        expect(draft()).toBe(tidied)
        await run(() => driver.undo(box()))
        expect(draft()).toBe(`${before}uh milk and bread`)
        expect(words.text()).toBe('uh milk and bread')
      }
    })

    it('a code block, and a sentence with a list below it', async () => {
      for (const text of ['```\nnpm test\n```', 'Buy:\n\n- milk\n- bread']) {
        await show()
        await open('')
        const words = await dictate(text)
        const tidied = draft()
        expect(words.text()).toBe(text)
        await swap(words, 'as it was said')
        expect(draft()).toBe('as it was said')
        await swap(words, text)
        expect(draft()).toBe(tidied)
      }
    })

    it('a list behind words of the line, and in front of some', async () => {
      await open('Buy now')
      await select(4)
      const words = await dictate('- milk\n- bread')
      expect(words.text()).toBe('- milk\n- bread')
      await swap(words, 'uh milk and bread ')
      expect(draft()).toBe('Buy uh milk and bread now')
    })

    it('in a list: lines become one item, and lines again', async () => {
      await open('- one')
      await select((await lettersNow()).length)
      const words = await dictate(' and\ntwo')
      const lines = draft()
      await swap(words, ' and uh two')
      expect(draft()).toBe('- one and uh two')
      await swap(words, ' and\ntwo')
      expect(draft()).toBe(lines)
    })

    it('beside bold words, with lines, and nothing of them is taken', async () => {
      await open('Please read **this file** today')
      await caretBefore('this file')
      const words = await dictate('the notes.\n\nThen ')
      const tidied = draft()
      expect(tidied?.replaceAll('*', '')).toBe(
        'Please read the notes.\n\nThen this file today',
      )
      await swap(words, 'the notes then ')
      expect(draft()?.replaceAll('*', '')).toBe(
        'Please read the notes then this file today',
      )
      await swap(words, 'the notes.\n\nThen ')
      expect(draft()?.replaceAll('*', '')).toBe(tidied?.replaceAll('*', ''))
    })

    it('in a numbered list the numbers go back too', async () => {
      await open('1. a\n2. b\n3. c\n4. d')
      await select((await lettersNow()).indexOf('c'))
      const words = await dictate('One.\n\nTwo. ')
      expect(draft()).toBe('1. a\n2. b\n3. One.\n4. Two. c\n5. d')
      await swap(words, 'one two ')
      expect(draft()).toBe('1. a\n2. b\n3. one two c\n4. d')
      await swap(words, 'One.\n\nTwo. ')
      expect(draft()).toBe('1. a\n2. b\n3. One.\n4. Two. c\n5. d')
    })

    it('a done task stays done', async () => {
      await open('- [x] now\n- [ ] later')
      await select((await lettersNow()).indexOf('now'))
      const words = await dictate('one\ntwo ')
      // Today's box makes a plain item below a task, as Enter does there.
      expect(draft()).toMatch(
        /^- \[x\] one\n- (\[ \] )?two now\n- \[ \] later$/,
      )
      await swap(words, 'one two ')
      expect(draft()).toBe('- [x] one two now\n- [ ] later')
    })

    it('a list in front of the words of a line', async () => {
      await open('Check now')
      await select(0)
      const words = await dictate('- milk\n- bread')
      expect(words.text()).toBe('- milk\n- bread')
      await swap(words, 'uh milk and bread ')
      expect(draft()?.replace(/\s+/g, ' ')).toBe('uh milk and bread Check now')
    })

    it.each([
      ['a line', 'Check now', 0, 'One.\n\nTwo. ', 'one two '],
      ['a list in front', 'Check now', 0, '- milk\n- bread', 'uh milk '],
      ['an item', '1. a\n2. b\n3. c', 2, 'One.\n\nTwo. ', 'one two '],
      ['a task', '- [x] a\n- [ ] b', 0, 'One.\n\nTwo. ', 'one two '],
      ['an empty box', '', 0, '- milk\n- bread', 'uh milk and bread'],
    ])(
      'at the start of %s, through undo and back',
      async (_name, text, at, tidied, raw) => {
        await open(text)
        await select(at)
        const words = await dictate(tidied)
        const first = draft()
        await swap(words, raw)
        const second = draft()
        await run(() => driver.undo(box()))
        expect([draft(), words.text()]).toEqual([first, tidied])
        await swap(words, raw)
        expect([draft(), words.text()]).toEqual([second, raw])
        await swap(words, tidied)
        await run(() => driver.undo(box()))
        expect([draft(), words.text()]).toEqual([second, raw])
      },
    )

    it.each([
      ['in front', 'the log ', 'uh the log '],
      ['behind', 'the log ', 'the log yeah '],
      ['on both sides', 'the log ', 'uh the log yeah '],
      ['less', 'the log is fine ', 'the log '],
    ])(
      'more or fewer words %s, there and back, through undo and redo',
      async (_name, tidied, raw) => {
        await open('Check now')
        await select(6)
        const words = await dictate(tidied)
        await swap(words, raw)
        await swap(words, tidied)
        const is = (text: string) =>
          expect([draft(), words.text()]).toEqual([`Check ${text}now`, text])
        await run(() => driver.undo(box()))
        is(raw)
        await run(() => driver.undo(box()))
        is(tidied)
        await run(() => driver.redo(box()))
        is(raw)
        await swap(words, tidied)
        is(tidied)
        await run(() => driver.undo(box()))
        await swap(words, tidied)
        is(tidied)
      },
    )

    it('takes no typed "uh" for its own after a swap that was undone', async () => {
      await open('Check now')
      await select(6)
      const words = await dictate('the log ')
      await swap(words, 'uh the log ')
      await run(() => driver.undo(box()))
      await select(6)
      await type('uh ')
      await select((await lettersNow()).length)
      await run(() => driver.type(box(), '!'))
      await run(() => driver.undo(box()))
      expect(words.text()).not.toBe('uh the log ')
      await swap(words, 'the log ')
      expect(draft()).toContain('uh the log')
    })

    it('takes no "uh" for its own that the person typed', async () => {
      await open('Check now')
      await select(6)
      const words = await dictate('the log ')
      await select(6)
      await type('uh ')
      expect(words.text()).toBe('the log ')
      await swap(words, 'uh the log ')
      expect(draft()).toBe('Check uh uh the log now')
      await swap(words, 'the log ')
      expect(draft()).toBe('Check uh the log now')
    })

    it('lines beside bold words, with the caret elsewhere by then', async () => {
      await open('Please read **this file** today')
      await caretBefore('this file')
      const place = await hold()
      await select(0)
      let words: PlacedWords | undefined
      const text = 'One.\n\nTwo. '
      await run(() => {
        place.insert(text, { heard: text, placed: (each) => (words = each) })
      })
      expect(words?.text()).toBe(text)
      await swap(words as PlacedWords, 'one two ')
      expect(draft()?.replaceAll('*', '')).toBe(
        'Please read one two this file today',
      )
    })

    it.runIf(driver.bold)('keeps the style they were given since', async () => {
      await open('Check now')
      await select(6)
      const words = await dictate('the log ')
      await select(6, 13)
      await run(() => driver.bold?.(box()))
      await select(0)
      expect(words.text()).toBe('the log ')
      await swap(words, 'uh the log ')
      expect(draft()).toMatch(/^Check \*\*uh the log ?\*\* ?now$/)
    })

    it.each(
      [
        ['- milk\n- bread', 'uh milk '],
        ['the log ', 'uh the log '],
        [' One.\n\nTwo.', ' one two'],
      ].flatMap(([tidied, raw]) =>
        ['then', 'end'].map((at) => [tidied, raw, at] as const),
      ),
    )(
      'takes no typed words when bold ones show their marks between two swaps (%j, %j, before %j)',
      async (tidied, raw, at) => {
        await open('Buy then **bold end** now')
        await caretBefore(at)
        const words = await dictate(tidied)
        const click = () => caretBefore('old')
        await click()
        await swap(words, raw)
        await run(() => driver.undo(box()))
        await click()
        await swap(words, raw)
        await click()
        await swap(words, tidied)
        await click()
        await swap(words, raw)
        await select(0)
        await type('X')
        // Every letter the person had, in its order, and the words once.
        const left = draft()?.replace(/[*\s]/g, '') ?? ''
        const said = raw.replace(/\s/g, '')
        expect(left.split(said)).toHaveLength(2)
        expect(left.replace(said, '')).toBe('XBuythenboldendnow')
      },
    )

    it('knows its words when bold ones hide their marks as they come', async () => {
      for (const text of ['**bold start** then', '**bold start** then more']) {
        await show()
        await open(text)
        await select((await lettersNow()).indexOf('then') + 4)
        const place = await hold()
        await caretBefore('old')
        let words: PlacedWords | undefined
        const said = ' One.\n\nTwo.'
        let done = false
        await run(() => {
          done = place.insert(said, {
            heard: said,
            placed: (each) => (words = each),
          })
        })
        expect(done).toBe(true)
        expect(words?.text()).toBe(said)
        expect(await swap(words as PlacedWords, ' one two')).toBe(true)
        expect(draft()?.replaceAll('*', '')).toBe(
          text.replaceAll('*', '').replace('then', 'then one two'),
        )
      }
    })

    it.each([
      ['', '- ee', '- aa\n  - one two\n- ee'],
      ['', '', '- aa\n  - one two'],
    ])('an item of its own list stays one (%j, %j)', async (_, below, want) => {
      await open(`- aa\n  - \n${below}`.trimEnd() + (below ? '' : ' '))
      await select(3)
      const words = await dictate('One.\n\nTwo.')
      await swap(words, 'one two')
      expect(draft()?.trim()).toBe(want)
      expect(words.text()).toBe('one two')
    })

    it('over all items of a list below another', async () => {
      await open('- aa\n  - bb\n  - cc\n- ee')
      await select(3, 8)
      await put(await hold(), 'one two')
      expect(draft()).toBe('- aa\n  - one two\n- ee')
    })

    it('tells a code block from the same words as a sentence, after an undo', async () => {
      await open('')
      await select(0)
      const code = '```\nnpm test\n```'
      const words = await dictate(code)
      await swap(words, 'npm test')
      await swap(words, code)
      await run(() => driver.undo(box()))
      expect(draft()).toBe('npm test')
      expect(words.text()).toBe('npm test')
      await swap(words, code)
      expect(draft()).toBe(code)
    })

    it('knows its words after one swap and one undo, at the end of a line', async () => {
      for (const text of ['Buy', '- Buy', 'Buy\n\nand more']) {
        await show()
        await open(text)
        await select((await lettersNow()).indexOf('Buy') + 3)
        const words = await dictate('- milk\n- bread')
        const first = draft()
        const tidied = words.text()
        await swap(words, ' uh milk')
        await run(() => driver.undo(box()))
        expect([draft(), words.text()]).toEqual([first, tidied])
        expect(tidied).toBe('- milk\n- bread')
      }
    })

    it.runIf(driver.nest)(
      'knows its words when their line becomes an item',
      async () => {
        await open('x')
        await select(1)
        const words = await dictate(' the log')
        await select(0)
        for (const letter of ['-', ' ']) await type(letter)
        expect(words.text()).toBe(' the log')
        await swap(words, ' uh the log')
        expect(draft()).toContain('x uh the log')
      },
    )

    it('the caret behind a list is behind the sentence it is swapped for', async () => {
      await open('\n\nand more')
      await select(0)
      const words = await dictate('- milk\n- bread')
      await select((await lettersNow()).indexOf('bread') + 5)
      await swap(words, 'uh milk and bread')
      await type('X')
      expect(draft()).toContain('uh milk and breadX\n')
    })

    it('another chat with the same words keeps its own', async () => {
      drafts.set('one', 'the log')
      drafts.set('two', '')
      await show(chat('one'), chat('two'))
      const words = await dictate('the log', 'two')
      expect(words.element()).toBe(box('two'))
      await swap(words, 'uh the log')
      expect([draft('one'), draft('two')]).toEqual(['the log', 'uh the log'])
    })

    it('is over when the chat is left', async () => {
      await open('Check now')
      const words = await dictate('the log ')
      await show()
      expect(words.text()).toBeNull()
      expect(words.replace('no')).toBe(false)
      expect(() => words.release()).not.toThrow()
    })
  })
}
