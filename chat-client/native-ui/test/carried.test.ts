import { describe, expect, test } from 'vitest'
import type { Message, Question, Thing } from '../../ui/src/api'
import { message, open, pick, type World, world } from './fake'

type Host = Awaited<ReturnType<typeof open>>['host']

const ana = { name: 'ana', display_name: 'Ana' }
const bia = { name: 'bia', display_name: 'Bia Souza' }
const caio = { name: 'caio', display_name: 'Caio Lima' }

const question = (more: Partial<Question> = {}, chosen: Record<string, Partial<Question['options'][number]>> = {}) => ({
  question: 'When do we meet?',
  several: false,
  count: false,
  options: ['Thu 15:00', 'Fri 10:00', 'Monday'].map((text) => ({
    text,
    mine: false,
    my_number: null,
    people: [],
    total: 0,
    ...chosen[text],
  })),
  waiting: [],
  asked: 0,
  answered: 0,
  ...more,
})
const thing = (more: Partial<Thing>): Thing => ({
  kind: 'ticket',
  id: 'web-31',
  key: 'WEB-31',
  title: 'The page is slow',
  text: '',
  state: '',
  tone: 'neutral',
  url: '',
  lanes: [],
  marks: [],
  rows: [],
  ...more,
})

async function general(w: World, ui: Record<string, unknown> = {}, more: Record<string, (p: any) => unknown> = {}) {
  const opened = await open(w, ui, more)
  await opened.host.itemPress('conversations', 'general')
  await opened.host.tick(20)
  return opened
}
const one = async (of: Partial<Message>, ui: Record<string, unknown> = {}, more = {}) => {
  const w = world()
  w.messages = [message('m', 3, of.said ?? '', of)]
  return { w, ...(await general(w, ui, more)) }
}
const row = (host: Host) => host.items('messages').at(-1) as Record<string, any>
const press = async (host: Host, tag: string) => {
  await host.itemPress('messages', 'm', tag)
  await host.tick(20)
}

describe('a question', () => {
  test('stands with its answers, who chose each, and for whom it waits', async () => {
    const ask = question(
      { answered: 2, asked: 3, waiting: [ana] },
      { 'Thu 15:00': { people: [bia, caio] }, Monday: { people: [], mine: false } },
    )
    const { host } = await one({ ask, text: 'When do we meet? Thu 15:00, Fri 10:00 or Monday', said: '' })
    const { asked, hasText } = row(host)
    expect([asked.on, asked.question, asked.foot, hasText]).toEqual([
      true,
      'When do we meet?',
      'Waiting for you',
      false,
    ])
    expect([asked.choice0, asked.choice1, asked.choice2].map((c) => [c.text, c.hasFigure, c.hasCrew, c.who])).toEqual([
      ['Thu 15:00', true, true, 'Bia, Caio'],
      ['Fri 10:00', true, false, 'Nobody'],
      ['Monday', false, false, 'Nobody'],
    ])
    expect(asked.choice3.on).toBe(false)
  })

  test('puts answers that have no room side by side under the others', async () => {
    const ask = question()
    ask.options = ['Pizza', 'Sushi', 'Salad', 'Soup', 'Nothing'].map((text) => ({ ...ask.options[0], text }))
    const { host } = await one({ ask })
    const beside = () => {
      const { room, wide } = row(host).asked
      return Math.floor((room - 18) / (wide + 6))
    }
    expect(beside()).toBe(3)
    await host.env({ width: 1440, windowClass: 'wide' })
    expect([beside(), row(host).asked.room]).toEqual([5, 560])
  })

  test('is answered by a press, and the same press takes it back', async () => {
    let mine = false
    const { host, did, w, say } = await one(
      { ask: question() },
      {},
      {
        'message::answer': (p: { on: boolean }) => {
          mine = p.on
          return { message: message('m', 3, '', { ask: question({}, { Monday: { mine } }) }) }
        },
      },
    )
    await press(host, 'choice-2')
    expect(did('message::answer')).toEqual([{ message: 'm', option: 2, on: true }])
    w.messages = [message('m', 3, '', { ask: question({ answered: 1 }, { Monday: { mine: true, people: [ana] } }) })]
    await say({ type: 'message', conversation: 'general', id: 'm' } as never)
    await say({ type: 'reload', conversation: 'general' })
    expect([row(host).asked.choice2.who, row(host).asked.choice2.label]).toEqual(['You', 'Monday, your answer'])
    await press(host, 'choice-2')
    expect(did('message::answer').at(-1)).toEqual({ message: 'm', option: 2, on: false })
    expect(host.toasts).toEqual([])
  })

  test('that asks how many takes a number, which can be changed and taken back', async () => {
    const said = ['3', '0', '12']
    const ui = { prompt: () => said.shift() ?? null, actionMenu: pick('Change how many', 'Take it back') }
    const answers = (p: { on: boolean }) => ({
      message: message('m', 3, '', { ask: question({ count: true }, { Monday: { mine: p.on } }) }),
    })
    const { host, did, w, say } = await one({ ask: question({ count: true }) }, ui, { 'message::answer': answers })
    await press(host, 'choice-2')
    expect(did('message::answer')).toEqual([{ message: 'm', option: 2, on: true, number: 3 }])
    await press(host, 'choice-1')
    expect(host.toasts.at(-1)?.text).toBe('Say how many: 1 to 999.')
    w.messages = [
      message('m', 3, '', {
        ask: question({ count: true, answered: 1 }, { Monday: { mine: true, my_number: 3, total: 3, people: [ana] } }),
      }),
    ]
    await say({ type: 'reload', conversation: 'general' })
    expect([row(host).asked.choice2.who, row(host).asked.foot]).toEqual(['3 · You', 'Monday goes first, 3 of them'])
    await press(host, 'choice-2')
    expect(did('message::answer').at(-1)).toEqual({ message: 'm', option: 2, on: true, number: 12 })
    await press(host, 'choice-2')
    expect(did('message::answer').at(-1)).toEqual({ message: 'm', option: 2, on: false })
  })

  test('pressed again while an answer is on its way, the last press goes after it', async () => {
    const pressed = async (several: boolean, ...tags: string[]) => {
      const answers: (() => void)[] = []
      const { host, did } = await one(
        { ask: question({ several }) },
        {},
        {
          'message::answer': () =>
            new Promise((done) => {
              answers.push(() => done({ message: null }))
            }),
        },
      )
      for (const tag of tags) await press(host, tag)
      expect(did('message::answer').length).toBe(1)
      for (let i = 0; i < tags.length; i++) {
        answers[i]?.()
        await host.tick(20)
      }
      return did('message::answer').map((p) => [p.option, p.on])
    }
    expect(await pressed(false, 'choice-0', 'choice-1')).toEqual([
      [0, true],
      [1, true],
    ])
    // Of one answer only the last press counts; the same one twice is one.
    expect(await pressed(false, 'choice-0', 'choice-1', 'choice-2')).toEqual([
      [0, true],
      [2, true],
    ])
    expect(await pressed(false, 'choice-0', 'choice-1', 'choice-0')).toEqual([[0, true]])
    expect(await pressed(false, 'choice-0', 'choice-0')).toEqual([[0, true]])
    // Of several each does.
    expect(await pressed(true, 'choice-0', 'choice-1', 'choice-2')).toEqual([
      [0, true],
      [1, true],
      [2, true],
    ])
  })

  test('back to the first answer before the second got there is the first again', async () => {
    const answers: (() => void)[] = []
    const { host, did } = await one(
      { ask: question({ answered: 1 }, { 'Thu 15:00': { mine: true, people: [ana] } }) },
      {},
      {
        'message::answer': () =>
          new Promise((done) => {
            answers.push(() => done({ message: null }))
          }),
      },
    )
    await press(host, 'choice-1')
    // The list still shows it as theirs.
    await press(host, 'choice-0')
    answers[0]()
    await host.tick(20)
    expect(did('message::answer').map((p) => [p.option, p.on])).toEqual([
      [1, true],
      [0, true],
    ])
  })

  test('says when the answer did not get there, and when it waits', async () => {
    const still = { message: message('m', 3, '', { ask: question() }) }
    const w = world()
    w.messages = [message('m', 3, '', { ask: question() })]
    const { host } = await general(w, {}, { 'message::answer': () => still })
    await press(host, 'choice-0')
    expect(host.toasts.at(-1)?.text).toBe('Your answer did not get there. Press it again.')
    w.failing['message::answer'] = 'You are not in this channel.'
    await press(host, 'choice-0')
    expect(host.toasts.at(-1)?.text).toBe('You are not in this channel.')

    const off = world()
    off.status = { ...off.status, online: false }
    off.messages = w.messages
    const away = await general(
      off,
      {},
      {
        'message::answer': () => ({
          message: message('m', 3, '', { ask: question({}, { 'Thu 15:00': { mine: true } }) }),
        }),
      },
    )
    await press(away.host, 'choice-0')
    expect(away.host.toasts.at(-1)?.text).toBe('Your answer goes out once the team can be reached.')
  })

  test('of a message that waits here is not answered yet, and one that was deleted shows none', async () => {
    const { host, did } = await one({ ask: question(), seq: 0, sending: 'waiting' } as Partial<Message>)
    await press(host, 'choice-0')
    expect(did('message::answer')).toEqual([])
    const gone = await one({ ask: question(), things: [thing({})], deleted: true })
    expect([row(gone.host).asked.on, row(gone.host).thing0.on]).toEqual([false, false])
  })
})

describe('a card', () => {
  test('of a ticket says in which column it is, one of a pull request what its checks say, one of a table its rows', async () => {
    const { host } = await one({
      said: 'look',
      things: [
        thing({ state: 'Doing', lanes: ['To do', 'Doing', 'Done'], url: 'https://team.example/web-31' }),
        thing({
          kind: 'pull',
          key: '#212',
          title: 'Faster page',
          state: 'Open',
          tone: 'success',
          marks: [
            { name: 'build', tone: 'success' },
            { name: 'test', tone: 'danger' },
          ],
        }),
        thing({
          kind: 'rows',
          key: '',
          title: 'orders',
          rows: [
            { name: 'Mon', value: 12, shown: '12' },
            { name: 'Tue', value: 30, shown: '30' },
          ],
        }),
      ],
    })
    const { thing0, thing1, thing2, thing3, hasText } = row(host)
    expect(hasText).toBe(true)
    expect(thing0).toMatchObject({ worker: 'Kanban', key: 'WEB-31', hasLanes: true, hasState: false, opens: true })
    expect(thing0.lanes.map((l: { title: string; state: string }) => [l.title, l.state])).toEqual([
      ['To do', 'done'],
      ['Doing', 'active'],
      ['Done', 'pending'],
    ])
    expect(thing1).toMatchObject({
      worker: 'GitHub',
      state: 'Open',
      hasState: true,
      checks: [1, 1],
      text: 'Failed: test · 1 of 2 checks passed',
      opens: false,
    })
    expect(thing2).toMatchObject({
      worker: 'Database',
      bars: [12, 30],
      barNames: ['Mon', 'Tue'],
      text: 'Mon 12 · Tue 30',
    })
    expect(thing3.on).toBe(false)
  })

  test('of a kind that nobody knows is quiet, and says whose it is', async () => {
    const { host } = await one({ things: [thing({ kind: 'invoice', title: 'March', text: 'Paid', key: '' })] })
    expect(row(host).thing0).toMatchObject({ worker: 'Invoice', title: 'March', text: 'Paid', hasLanes: false })
  })

  test('opens where it leads, and one of the own computer opens on no phone', async () => {
    const things = [
      thing({ url: 'https://team.example/web-31' }),
      thing({ url: 'http://localhost:3113/#/worker/kanban' }),
    ]
    const { host } = await one({ things })
    await press(host, 'thing-0')
    expect(host.opened).toEqual(['https://team.example/web-31'])
    expect([row(host).thing0.opens, row(host).thing1.opens]).toEqual([true, false])
    await press(host, 'thing-1')
    expect(host.toasts.at(-1)?.text).toBe("This can't be opened from here.")
    // The same press on nothing at all is no press.
    expect(host.opened).toHaveLength(1)
  })
})

describe('a voice message', () => {
  const file = { id: 'v', name: 'voice.wav', mime: 'audio/wav', size: 3000, width: null, height: null }
  const voice = { file, seconds: 68, peaks: [0, 50, 100], words: 'We ship on Thursday' }

  test('stands with its waves, how long it is and the words, and its file is not there twice', async () => {
    const { host } = await one({ voice, files: [file] })
    expect(row(host)).toMatchObject({
      voice: { on: true, peaks: [0, 0.5, 1], length: '1:08', words: 'We ship on Thursday', hasWords: true },
      file0: { on: false },
    })
  })

  test('is heard in a sheet, on a press there, and its file can be had', async () => {
    const { host } = await one({ voice, files: [file] })
    await press(host, 'play')
    expect(host.prop('player', 'open')).toBe(true)
    const html = String(host.prop('sound', 'html'))
    expect(html).toContain(`data:audio/wav;base64,${Buffer.alloc(3000, 1).toString('base64')}`)
    expect(html).toContain('height:50%')
    await host.press('sound-file')
    await host.tick(20)
    expect(host.menus).toHaveLength(1)
    await host.emit('player', 'dismiss')
    expect(host.prop('player', 'open')).toBe(false)
  })

  test('of more than the app takes in a page is saved to be heard, and one that does not come says why', async () => {
    const long = { ...voice, file: { ...file, size: 5_000_000 } }
    const { host } = await one({ voice: long, files: [long.file] })
    await press(host, 'play')
    expect(host.prop('why', 'text')).toBe('It is too long to be heard here. Save it, and open it from there.')
    const none = await one(
      { voice, files: [file] },
      {},
      {
        'file::part': () => {
          throw new Error('NOT_FOUND: The file is not on the server.')
        },
      },
    )
    await press(none.host, 'play')
    expect(none.host.prop('why', 'text')).toBe('The file is not on the server.')
  })
})
