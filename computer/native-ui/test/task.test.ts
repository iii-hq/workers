/** A task on the computer of the engine (D16): the sentence, the steps, the question. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { ASKING, MAC, NOW, SANDBOX, TASK } from './data'
import { acme, app, called, changes, read, visible, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function task(world: World = acme(), session = 'c1'): Promise<World> {
  host = await app(world)
  await host.mount('task', { session })
  await host.tick(10)
  return world
}
const items = () =>
  (host.prop('steps', 'items') as { title: string; state: string; end?: string }[]).map((s) => [
    s.title,
    s.state,
    s.end,
  ])
const runs = () => called(host, 'computer::run')

describe('a task that asks', () => {
  it('is a sentence, its steps, and the field it stopped at', async () => {
    await task()
    expect(read(host).slice(0, 2)).toEqual(['This Mac', 'A task waits for you'])
    const parts = host.prop('sentence', 'parts') as (string | { text: string })[]
    expect(parts.map((p) => (typeof p === 'string' ? p : p.text)).join(' ')).toBe(
      'In Tally , until delivery 4418 is on the stock sheet',
    )
    expect(items()).toEqual([
      ['Pressed “Add a line”', 'done', '5 s'],
      ['Typed into “Delivery”', 'done', '4 s'],
      ['Typed into “Count”', 'done', '8 s'],
      ['Type into “Shelf”', 'pending', 'waits'],
    ])
    expect(host.prop('asks', 'text')).toBe('What goes in “Shelf”?')
    expect(read(host, 'question')).toContain('You gave it Delivery and Count, not this one.')
  })

  it('answers with that text alone, and the worker adds what it had', async () => {
    await task()
    await host.type('answer-text', 'C-14')
    await host.press('go-on')
    await host.tick(100)
    expect(runs()).toEqual([
      {
        session_id: 'c1',
        // The worker keeps its goal and its app.
        goal: '',
        inputs: { Shelf: 'C-14' },
        answers: 'run-1',
        background: true,
      },
    ])
    expect(visible(host, 'question')).toBe(false)
    expect(read(host)[1]).toBe('A task is on')
  })

  it('what was written for one question is not the answer to the next one', async () => {
    const world = await task()
    await host.type('answer-text', 'C-14')
    world.tasks.c1 = { ...TASK, run: 'run-9', asks: 'Password' }
    await changes(host, world, 'c1', { run: { ...ASKING, run: 'run-9' } }, 'run')
    expect(host.prop('asks', 'text')).toBe('What goes in “Password”?')
    expect(host.prop('answer-text', 'value')).toBe('')
    expect(host.prop('go-on', 'enabled')).toBe(false)
  })

  it.each([
    ['Password', false, 'password'],
    ['Пароль', false, 'password'],
    ['Passwort', false, 'password'],
    ['Mot de passe', false, 'password'],
    ['Kennwort', false, 'password'],
    ['CVV', false, 'password'],
    // Its app says it hides what is typed, whatever it is called.
    ['Chave de acesso', true, 'password'],
    ['Shelf', false, undefined],
  ])('a field that hides what is typed hides it here too: %s', async (asks, asks_secret, keyboard) => {
    await task(acme({ tasks: { c1: { ...TASK, asks, asks_secret } } }))
    expect(host.prop('answer-text', 'keyboard') ?? undefined).toBe(keyboard)
  })

  it('whose task it is, and a step that was refused', async () => {
    const run = { ...ASKING, stage: 'running', conversation: { id: 'chat-7', name: 'Count shelf C' } }
    const world = acme({ sessions: [{ ...MAC, run }], tasks: { c1: { ...TASK, ...run } } })
    world.acts = world.acts.map((a) => (a.action === 'invoke' ? { ...a, ok: false } : a))
    await task(world)
    expect(read(host)[1]).toBe('An agent’s task is on')
    expect(items()[0].slice(0, 2)).toEqual(['Pressed “Add a line”', 'failed'])
    await changes(host, world, 'c1', { run: { ...run, stage: 'ended', ended_ms: NOW } }, 'run')
    expect(read(host)[1]).toBe('An agent’s task ended')
  })

  it('one that waited too long says so, and can only be ended', async () => {
    await task(acme({ tasks: { c1: { ...TASK, answerable: false } } }))
    expect(host.prop('too-late', 'text')).toMatch(/^It waited too long/)
    expect(visible(host, 'answer-text')).toBe(false)
    expect(host.prop('go-on', 'enabled')).toBe(false)
    await host.press('end')
    await host.tick(100)
    expect(called(host, 'computer::run::stop')).toEqual([{ session_id: 'c1', run: 'run-1' }])
    expect(items().at(-1)?.slice(0, 2)).toEqual(['Interrupted', 'failed'])
  })

  it('ending one that had ended says that, not that it was ended now', async () => {
    const world = await task()
    host.dispose()
    host = await app(world, { calls: { 'computer::run::stop': () => ({ ok: true, was_running: false }) } })
    await host.mount('task', { session: 'c1' })
    await host.tick(10)
    await host.press('end')
    expect(host.toasts.at(-1)?.text).toBe('It had ended already')
  })
})

describe('how it ended', () => {
  const ended = (status: string, reason?: string) =>
    acme({
      sessions: [{ ...MAC, run: { ...ASKING, stage: 'ended' } }],
      tasks: { c1: { ...TASK, stage: 'ended', status, reason } },
    })

  it('the next one is written in peace: news of the computer do not take its form away', async () => {
    const world = ended('done')
    await task(world)
    await host.tick(1_000)
    await host.press('another')
    await host.type('app', 'Tal')
    await changes(host, world, 'c1', { name: 'The stock room' }, 'name')
    expect(read(host).join()).toContain('It uses the screen like a person would')
    expect(host.prop('app', 'value')).toBe('Tal')
  })

  it.each([
    ['done', 'It says the task is done', 'done'],
    ['max_steps', 'It used all its steps', 'failed'],
    ['judge_unavailable', 'There is no model to choose its steps', 'failed'],
    ['something_newer', 'It ended', 'pending'],
  ])('%s', async (status, title, state) => {
    await task(ended(status, 'why'))
    expect(items().at(-1)?.slice(0, 2)).toEqual([title, state])
  })
})

describe('a new one', () => {
  it('says what it may type, hides a secret, and runs in the background', async () => {
    const world = await task(acme({ sessions: [MAC], tasks: {} }))
    expect(host.prop('start', 'enabled')).toBe(false)
    await host.type('app', 'Tally')
    await host.submit('app')
    await host.type('goal', 'I am signed in')
    await host.type('field', 'Password')
    expect(host.prop('text', 'keyboard')).toBe('password')
    await host.type('text', 'open sesame')
    await host.press('add-pair')
    expect(read(host).join()).toContain('Hidden')
    expect(read(host).join()).not.toContain('open sesame')
    await host.press('start')
    await host.tick(100)
    expect(runs()).toEqual([
      expect.objectContaining({
        session_id: 'c1',
        app_name: 'Tally',
        goal: 'I am signed in',
        inputs: { Password: 'open sesame' },
        background: true,
      }),
    ])
    expect(read(host)[1]).toBe('A task is on')
    await changes(host, world, 'c1', { run: { ...ASKING, run: 'run-2', stage: 'ended', ended_ms: NOW } }, 'run')
    expect(visible(host, 'steps')).toBe(true)
  })

  it('a computer whose apps can’t be read says what to do instead', async () => {
    await task(acme({ sessions: [SANDBOX] }), 'c2')
    expect(read(host, 'cannot')[0]).toBe('No tasks on this computer')
  })
})
