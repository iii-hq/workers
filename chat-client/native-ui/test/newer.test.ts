/** What the page does in an iii app with the field for messages: where the caret is, what lies over it, a held message. */
import { describe, expect, test } from 'vitest'
import type { ThingKind } from '../../ui/src/api'
import { draws13, message, open, person, pick, talk, type World, world } from './fake'

type Opened = Awaited<ReturnType<typeof open>>
type Host = Opened['host']
const ana = { name: 'ana', display_name: 'Ana' }
const bia = { name: 'bia', display_name: 'Bia Souza' }
const caio = { name: 'caio', display_name: 'Caio Lima' }

async function general(w: World = world(), ui = {}, more: Record<string, (p: any) => unknown> = {}) {
  w.people = [ana, bia, caio].map((p) => person(p))
  w.conversations = w.conversations.map((c) =>
    c.id === 'general' ? talk('general', 'open', 'general', { people: [ana, bia, caio] }) : c,
  )
  const opened = await open(w, ui, more)
  await opened.host.itemPress('conversations', 'general', { testTag: 'conversation-row' })
  await opened.host.tick(20)
  return { ...opened, w, field: opened.host.field('message') }
}
const tap = async (host: Host, tag: string) => {
  await host.press(tag)
  await host.tick(20)
}
const computer = async (host: Host) => {
  await host.env({ windowClass: 'wide', platform: 'macos', width: 1368, height: 900 })
  await host.tick(20)
}
const has = (host: Host, tag: string) => host.findAll(tag).length > 0
const picked = (host: Host) =>
  host
    .findAll({ type: 'ListRow' })
    .filter((c) => c.props?.selected && String(c.props.testTag).startsWith('choice-'))
    .map((c) => c.props?.title)

describe.runIf(draws13)('the field of a newer app', () => {
  test('a name is completed where the caret is, with the keys, and what follows it stays', async () => {
    const { host, field } = await general()
    await field.type('ask  before noon')
    await field.select(4)
    await field.type('@')
    await host.tick(20)
    expect(has(host, 'choices')).toBe(true)
    const [first] = picked(host)
    await field.key('arrowdown')
    await host.tick(20)
    expect(picked(host)).toHaveLength(1)
    expect(picked(host)[0]).not.toBe(first)
    await field.key('arrowup')
    await host.tick(20)
    expect(picked(host)).toEqual([first])
    await field.type('cai')
    await host.tick(20)
    expect(await field.key('enter')).toBe('key')
    await host.tick(20)
    expect([field.text, field.caret, has(host, 'choices')]).toEqual(['ask @caio  before noon', [10, 10], false])
  })

  test('Escape sends the list away for this word, and a press beside it does too', async () => {
    const { host, field } = await general()
    await field.type('@b')
    await host.tick(20)
    expect(await field.key('escape')).toBe('key')
    await host.tick(20)
    expect([field.text, has(host, 'choices')]).toEqual(['@b', false])
    await field.type('i')
    await host.tick(20)
    expect(has(host, 'choices')).toBe(false)
    await field.type(' and @b')
    await host.tick(20)
    expect(has(host, 'choices')).toBe(true)
    await host.emit('around-field', 'dismiss', [])
    await host.tick(20)
    expect(has(host, 'choices')).toBe(false)
  })

  test('words look as they will: marks, names and code', async () => {
    const { host, field } = await general()
    await field.type('**so** `x` @bia > no')
    await host.tick(20)
    expect(field.look).toEqual([
      { from: 0, to: 2, as: 'mark' },
      { from: 2, to: 4, as: 'strong' },
      { from: 4, to: 6, as: 'mark' },
      { from: 7, to: 8, as: 'mark' },
      { from: 8, to: 9, as: 'code' },
      { from: 9, to: 10, as: 'mark' },
      { from: 11, to: 15, as: 'name' },
    ])
  })

  test('a line too long to be looked through stays as it is typed, and those around it do not', async () => {
    const { host, field } = await general()
    const long = '**a '.repeat(400)
    await field.type(`**so**\n${long}\n_x_`)
    await host.tick(20)
    expect(field.look.map((l) => l.as)).toEqual(['mark', 'strong', 'mark', 'mark', 'em', 'mark'])
    expect(field.look[3].from).toBe(8 + long.length)
  })

  test('a mark goes around what is selected and off again, and pressed at its end it is left', async () => {
    const { host, field } = await general()
    await field.type('ship it now')
    await tap(host, 'format')
    await field.select(5, 7)
    await tap(host, 'mark-bold')
    expect([field.text, field.caret]).toEqual(['ship **it** now', [7, 9]])
    await tap(host, 'mark-bold')
    expect([field.text, field.caret]).toEqual(['ship it now', [5, 7]])
    await field.edit('ship ')
    await tap(host, 'mark-italic')
    expect([field.text, field.caret]).toEqual(['ship __', [6, 6]])
    await field.type('it')
    await tap(host, 'mark-italic')
    expect([field.text, field.caret]).toEqual(['ship _it_ ', [10, 10]])
  })

  test('a list goes on with the next line wherever it is, and an empty mark goes with its first half', async () => {
    const { host, field } = await general()
    await field.type('- one\n- two')
    await field.select(5)
    await field.type('\n')
    await host.tick(20)
    expect([field.text, field.caret]).toEqual(['- one\n- \n- two', [8, 8]])
    await field.edit('so ****', [5, 5])
    await field.edit('so ***', [4, 4])
    await host.tick(20)
    expect([field.text, field.caret]).toEqual(['so ', [3, 3]])
  })

  test('Enter sends, but is a line in code; the arrow up changes what one wrote last', async () => {
    const w = world()
    w.messages = [
      message('a', 1, 'mine', { person: ana, mine: true }),
      message('b', 2, 'theirs'),
      message('c', 3, 'gone', { person: ana, mine: true, deleted: true }),
    ]
    const { host, field, did } = await general(w)
    await field.type('```\ncode')
    await field.key('enter')
    await host.tick(20)
    expect([field.text, did('message::send')]).toEqual(['```\ncode\n', []])
    await field.edit('hello')
    expect(await field.key('enter')).toBe('send')
    await host.tick(20)
    expect([field.text, did('message::send')]).toMatchObject(['', [{ text: 'hello' }]])
    expect(await field.key('arrowup')).toBe('key')
    await host.tick(20)
    expect([field.text, has(host, 'cancel-edit')]).toEqual(['mine', true])
    expect(await field.key('escape')).toBe('key')
    await host.tick(20)
    expect([field.text, has(host, 'cancel-edit')]).toEqual(['', false])
  })

  test('an emoji, a link and the @ go where one writes', async () => {
    const { host } = await general(world(), { prompt: () => 'example.com/plan' })
    await computer(host)
    const field = host.field('message')
    await field.type('read the plan today')
    await field.select(9, 13)
    await tap(host, 'format')
    await tap(host, 'mark-link')
    expect([field.text, field.caret]).toEqual(['read the [plan](https://example.com/plan) today', [41, 41]])
    await field.edit('so  it is', [3, 3])
    await tap(host, 'mention')
    expect([field.text, field.caret]).toEqual(['so @ it is', [4, 4]])
  })

  test('files that are pasted or dropped go with the message', async () => {
    const { host, field, did } = await general(
      world(),
      {},
      {
        'file::add': (p: { name: string }) => ({ file: { id: `f-${p.name}` } }),
      },
    )
    expect(
      await field.paste({ files: [{ name: 'store.png', bytes: 'png', preview: 'data:image/png;base64,AA' }] }),
    ).toBe('files')
    await field.drop({ files: [{ name: 'plan.pdf', bytes: 'pdf' }] })
    await host.tick(50)
    await field.key('enter')
    await host.tick(50)
    expect(did('message::send')).toMatchObject([{ text: '', files: ['f-store.png', 'f-plan.pdf'] }])
    expect(host.files.kept).toEqual([])
  })

  test('what there is to choose is made with Tab, and stays words after Escape', async () => {
    const { host, field } = await general()
    const said = 'When do we go, Thu 15:00, Fri 10:00 or Monday?'
    await field.type(said)
    await host.tick(20)
    await field.key('escape')
    await host.tick(20)
    expect([has(host, 'make-it'), await field.key('tab')]).toEqual([false, 'system'])
    await field.edit(`${said.slice(0, -1)} or Friday?`)
    await host.tick(20)
    await field.key('tab')
    await host.tick(20)
    expect([has(host, 'ask'), host.findAll({ type: 'Band' }).map((b) => b.props?.fill)]).toEqual([
      true,
      expect.arrayContaining([expect.stringMatching(/^#[0-9A-Fa-f]{6}$/)]),
    ])
  })

  test('on a phone the keyboard goes when the answers are made, as they need its room', async () => {
    const { host, field } = await general()
    await field.type('When do we go, Thu 15:00, Fri 10:00 or Monday?')
    await tap(host, 'make-it')
    expect(host.focusRequests).toMatchObject([{ focused: false }])
    const other = await general()
    await computer(other.host)
    const wide = other.host.field('message')
    await wide.type('When do we go, Thu 15:00, Fri 10:00 or Monday?')
    await other.host.tick(20)
    await wide.key('tab')
    await other.host.tick(20)
    expect([has(other.host, 'ask'), other.host.focusRequests]).toEqual([true, []])
  })

  test('the list over the field stays under the head of the page, on a low phone too', async () => {
    const { host, field } = await general()
    const tall = async (height: number) => {
      await host.env({ height })
      await host.tick(20)
      return host.findAll({ type: 'Scroll' }).map((s) => s.props?.height)
    }
    await field.type('@')
    await host.tick(20)
    const all = (await tall(1000))[0] as number
    expect([all > 168, await tall(700), await tall(840)]).toEqual([true, [168], [Math.min(all, 216)]])
  })

  test('what is asked is one text with its mark, and a new line in it is a space', async () => {
    const { host, field } = await general()
    await field.type('When do we go, Thu 15:00, Fri 10:00 or Monday?')
    await tap(host, 'make-it')
    const question = host.field('ask-question')
    await question.edit('When do\nwe leave?')
    await host.tick(20)
    expect(host.find('ask-question')?.props).toMatchObject({
      value: 'When do we leave?',
      look: [{ from: 0, to: 17, as: 'strong' }],
    })
  })

  test('a draft of another machine is written on at its end', async () => {
    const w = world()
    const { host, field, say } = await general(w)
    await field.type('mine')
    await field.edit('', [0, 0])
    await host.tick(3000)
    w.drafts = [
      {
        conversation: 'general',
        title: 'general',
        kind: 'open',
        thread: null,
        text: 'from the Mac @b',
        at: 1_798_000_000_000,
      },
    ]
    await say({ type: 'personal', keys: ['draft:general'] })
    await host.tick(20)
    expect([field.text, field.caret, has(host, 'choices')]).toEqual(['from the Mac @b', [15, 15], true])
  })
})

describe.runIf(draws13)('a message in a newer app', () => {
  const two = () => {
    const w = world()
    w.messages = [message('a', 1, 'first'), message('b', 2, 'second')]
    return w
  }

  test('is held for its menu, and has no button for it', async () => {
    const { host } = await general(two())
    await host.itemLongPress('messages', 'a', { testTag: 'held-message' })
    await host.tick(20)
    expect([host.prop('menu-sheet', 'open'), has(host, 'menu-reply')]).toEqual([true, true])
  })

  test('has what is done most under a pointer: a reaction, the thread, and the menu with its lines', async () => {
    let lines: boolean[] = []
    const { host, did } = await general(two(), {
      actionMenu: (menu: { actions: { label: string; divider?: boolean }[] }) => {
        lines = menu.actions.map((a) => !!a.divider)
        return pick('Copy text')(menu)
      },
    })
    await computer(host)
    await host.itemPress('messages', 'b', { testTag: 'react-👍' })
    await host.tick(20)
    expect(did('message::react')).toEqual([{ message: 'b', emoji: '👍', on: true }])
    await host.itemPress('messages', 'a', { testTag: 'menu' })
    await host.tick(20)
    expect([lines[0], lines.filter(Boolean).length > 0]).toEqual([false, true])
    await host.itemPress('messages', 'a', { testTag: 'tool-reply' })
    await host.tick(20)
    expect(has(host, 'replies')).toBe(true)
  })
})

test.runIf(draws13)(
  'the panel to add lies over its button on a computer, and goes with a press beside it',
  async () => {
    const w = world()
    w.status = { ...w.status, can: { ...w.status.can, things: true } }
    const { host } = await general(w, {}, { 'thing::kinds': () => ({ kinds: [] as ThingKind[] }) })
    await computer(host)
    await tap(host, 'attach')
    expect(has(host, 'adding')).toBe(true)
    await host.emit('around-add', 'dismiss', [])
    await host.tick(20)
    expect(has(host, 'adding')).toBe(false)
  },
)
