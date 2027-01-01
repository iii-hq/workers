/** Who draws a canvas, giving it to somebody else, and the browser that makes its pictures. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, changed, DESKTOP, Held, PHONE, words } from './fake'
import { checkout, only, type Stage, type World } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})

const text = (tag: string) => host.prop(tag, 'text')
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const theOne = (w: World) => w.canvases[0]
const hands = () => called(host, 'canvas::hand')
const top = () => host.deck[host.deck.length - 1] as unknown as { name: string }

async function agent(stage: Stage, more: Partial<World> = {}, env: object = PHONE, before = (_: World) => {}) {
  const w = only(checkout(stage), more)
  before(w)
  host = await app(w, { env })
  await host.mount('agent', { id: 'checkout' })
  await host.tick(300)
  return w
}

describe('who draws it', () => {
  it('says who has it, who can have it, and what goes along', async () => {
    await agent('draft')
    expect([text('now'), text('now-line')]).toEqual(['Checkout redesign', 'Claude Code'])
    const rows = host.findAll({ type: 'ListRow' }).map((r) => [r.props?.title, r.props?.subtitle])
    expect(rows).toEqual([
      ['A new chat', 'Claude Code, account Studio'],
      ['A new chat', 'Claude Code, account Personal'],
      ['A new chat', 'Codex, account Client'],
      ['Fix the stock sync', 'Claude Code, busy now'],
      ['Brand book', 'Claude Code, last used Mon'],
    ])
    const said = words(host)
    for (const [n, what] of [
      ['8', 'screens'],
      ['3', 'rounds'],
      ['2', 'notes to send'],
    ]) {
      expect(said[said.indexOf(what) - 1]).toBe(n)
    }
    expect(said).toContain('Prices in Newsreader, everything else in Instrument Sans.')
  })
  it('opens its chat', async () => {
    await agent('draft')
    await host.press('chat')
    expect(host.chats).toEqual([{ session: 's-checkout-redesign' }])
  })
  it('says that nobody does, and that nothing was agreed', async () => {
    await agent('waiting', {}, PHONE, (w) => {
      theOne(w).agent = undefined
      theOne(w).agreed = []
    })
    expect(text('now')).toBe('Nobody draws it')
    expect(text('not-agreed')).toMatch(/^Nothing is written down yet/)
    expect(has('chat')).toBe(false)
  })
  it('says why a harness can’t be used, and never picks it', async () => {
    await agent('draft', {
      harnesses: [
        { id: 'claude-code', name: 'Claude Code', trouble: 'nobody is signed in' },
        { id: 'codex', name: 'Codex' },
      ],
    })
    expect(host.prop('to-claude-code', 'subtitle')).toBe('Claude Code: nobody is signed in')
    expect(host.prop('to-claude-code', 'enabled')).toBe(false)
    expect(host.prop('hand', 'a11yLabel')).toBe('Hand it to Codex')
    await host.press('hand')
    await host.settle()
    expect(hands()).toEqual([{ canvas_id: 'checkout', to: { harness: 'codex' } }])
  })
  it('keeps what it knows when nobody can say who else there is, and looks again', async () => {
    const w = await agent('draft', {
      broken: { 'canvas::agents': { code: 'offline', message: 'the harness worker isn’t running' } },
    })
    expect(text('now')).toBe('Checkout redesign')
    expect(host.prop('no-agents', 'detail')).toBe(
      'Something this needs isn’t running on the engine. Start it, then try again',
    )
    expect(host.prop('hand', 'enabled')).toBe(false)
    w.broken = {}
    await host.press('look-again')
    await host.settle()
    expect(host.findAll({ type: 'ListRow' })).toHaveLength(5)
  })
  it('says so when there is nobody at all', async () => {
    await agent('draft', { harnesses: [], talks: [] })
    expect(has('nobody')).toBe(true)
    expect(host.prop('hand', 'enabled')).toBe(false)
  })
  it('says that the canvas is gone', async () => {
    await agent('draft', {}, PHONE, (w) => {
      w.canvases = []
    })
    expect(words(host)).toContain('This canvas is gone')
  })
})

describe('giving it to somebody else', () => {
  it('hands it to a new chat of an account, and says what came of it', async () => {
    const w = await agent('draft')
    expect(host.prop('hand', 'a11yLabel')).toBe('Hand it to Claude Code')
    await host.press('to-claude-code personal')
    await host.press('hand')
    await host.settle()
    expect(hands()).toEqual([{ canvas_id: 'checkout', to: { harness: 'claude-code', account: 'personal' } }])
    expect(theOne(w).agent?.session_id).not.toBe('s-checkout-redesign')
    const said = words(host)
    expect(said).toContain('It was told of the 8 screens, the 3 rounds and what you agreed.')
    expect(said).toContain('Your notes wake it from now on.')
    expect(said).toContain('Checkout redesign stopped listening. Its chat is still there.')
  })
  it('hands it to a conversation that is open, by its name', async () => {
    await agent('draft')
    await host.press('to-s-brand-book')
    expect(host.prop('hand', 'a11yLabel')).toBe('Hand it to Brand book')
    await host.press('hand')
    await host.settle()
    expect(hands()).toEqual([{ canvas_id: 'checkout', to: { session_id: 's-brand-book' } }])
    expect(text('now')).toBe('Brand book')
  })
  it('gives it back', async () => {
    const w = await agent('draft')
    await host.press('hand')
    await host.settle()
    expect(host.prop('give-back', 'a11yLabel')).toBe('Give it back to Checkout redesign')
    await host.press('give-back')
    await host.settle()
    expect(theOne(w).agent?.session_id).toBe('s-checkout-redesign')
    expect(text('now')).toBe('Checkout redesign')
  })
  it('sends the notes that wait to the new one, and goes back to the canvas', async () => {
    const w = only(checkout('draft'))
    host = await app(w, { env: PHONE })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('agent')
    await host.tick(300)
    await host.press('hand')
    await host.settle()
    expect(text('send-it')).toBe('Send it the 2 notes')
    await host.press('send-it')
    await host.settle()
    expect(theOne(w).drafts).toHaveLength(0)
    expect(host.deck).toHaveLength(1)
    await changed(host, 'checkout', 'round')
    expect(text('panel-title')).toBe('Your notes are with Checkout, one page')
  })
  it('says before and after that what is being drawn stops', async () => {
    await agent('sent')
    expect(text('stops')).toBe('Checkout redesign is drawing round 4. That stops there, and what it drew stays.')
    await host.press('hand')
    await host.settle()
    expect(words(host)).toContain('Round 4 stopped there. What was drawn stays.')
  })
  it('says when the new one doesn’t hear the notes', async () => {
    await agent('draft', { deaf: 'this harness has no observers' })
    await host.press('hand')
    await host.settle()
    expect(host.prop('deaf', 'detail')).toBe(
      'Open the chat and say that there are notes, or hand the canvas to another one.',
    )
    expect(words(host)).not.toContain('Your notes wake it from now on.')
  })
  it('stays as it was when it couldn’t', async () => {
    const w = await agent('draft')
    w.talks = w.talks.filter((t) => t.session_id !== 's-brand-book')
    await host.press('to-s-brand-book')
    await host.press('hand')
    await host.settle()
    expect(host.toasts[0].text).toBe('Brand book isn’t there any more. Choose another one')
    expect(has('handed')).toBe(false)
    expect(host.prop('hand', 'loading')).not.toBe(true)
  })
  it('knows that it was given when only the answer was lost', async () => {
    const w = await agent('draft')
    w.lost.add('canvas::hand')
    await host.press('to-s-brand-book')
    await host.press('hand')
    await host.settle()
    expect(has('handed')).toBe(true)
    expect(text('now')).toBe('Brand book')
    expect(words(host)).not.toContain('Your notes wake it from now on.')
  })
  it('can’t be given twice while the first is on its way', async () => {
    const hold = new Held(['canvas::hand'])
    host = await app(only(checkout('draft')), { env: PHONE, hold })
    await host.mount('agent', { id: 'checkout' })
    await host.tick(300)
    await host.press('hand')
    expect(host.prop('hand', 'loading')).toBe(true)
    await hold.let(host, 'canvas::hand')
    expect(has('handed')).toBe(true)
  })
})

describe('many conversations', () => {
  const talks = Array.from({ length: 70 }, (_, i) => ({
    session_id: `t${i}`,
    title: `Talk ${i}`,
    harness: 'codex',
    busy: false,
    updated_at: 0,
  }))
  it('shows the last ones, and finds another by its words', async () => {
    await agent('draft', { talks })
    expect(has('to-t4')).toBe(true)
    expect(has('to-t5')).toBe(false)
    await host.press('others')
    await host.type('look', 'talk 66')
    await host.settle()
    await host.press('to-t66')
    expect(host.prop('hand', 'a11yLabel')).toBe('Hand it to Talk 66')
    await host.press('hand')
    await host.settle()
    expect(hands()).toEqual([{ canvas_id: 'checkout', to: { session_id: 't66' } }])
  })
  it('says so when none has them', async () => {
    await agent('draft', { talks })
    await host.press('others')
    await host.type('look', 'nothing')
    await host.settle()
    expect(words(host)).toContain('No open chat has these words.')
  })
})

describe('from the canvas', () => {
  it('is one press away when nobody answers', async () => {
    const w = only(checkout('waiting'))
    theOne(w).rounds[3].stuck = true
    host = await app(w, { env: DESKTOP })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('hand')
    expect(top().name).toBe('agent')
    await host.tick(300)
  })
})

describe('the browser that makes the pictures', () => {
  const missing = {
    noPictures: { code: 'chromium_missing', why: 'no Chromium' },
    browser: { state: 'missing' },
  } as const
  const canvas = async (more: Partial<World>) => {
    const w = only(checkout('calm'), more)
    host = await app(w, { env: PHONE })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    return w
  }
  const notice = (name: string) => host.prop('no-pictures', name)

  it('is brought at a press, says how far it is, and the pictures come', async () => {
    const w = await canvas(missing)
    expect(notice('headline')).toBe('The screens have no pictures yet')
    expect(notice('detail')).toBe('The engine needs a browser to draw them with, about 200 MB.')
    expect(text('install')).toBe('Install it')
    expect(called(host, 'canvas::pictures')).toEqual([{}])
    await host.press('install')
    await host.settle()
    expect(called(host, 'canvas::pictures')[1]).toEqual({ install: true })
    expect(notice('headline')).toBe('Getting the browser that draws the pictures')
    expect(has('install')).toBe(false)
    w.browser = { state: 'installing', progress: 0.427 }
    await host.tick(2100)
    expect(notice('detail')).toBe('42% so far. It goes on when you leave.')
    w.browser = { state: 'ready' }
    w.noPictures = undefined
    await host.tick(2100)
    await host.tick(300)
    expect(has('no-pictures')).toBe(false)
    const asked = called(host, 'canvas::pictures').length
    await host.tick(10_000)
    expect(called(host, 'canvas::pictures')).toHaveLength(asked)
  })
  it('makes the app ask again for the pictures that failed, and only then', async () => {
    const keys = (): string[] => JSON.stringify(host.tree()).match(/"key":"[^"]+-\d+[^"]*"/g) ?? []
    const w = await canvas(missing)
    const failed = keys()
    expect(failed.length).toBeGreaterThan(0)
    await changed(host, 'checkout', 'boards')
    expect(keys()).toEqual(failed)
    w.browser = { state: 'ready' }
    w.noPictures = undefined
    await changed(host, 'checkout', 'pictures')
    const now = keys()
    expect(now).toHaveLength(failed.length)
    expect(now.filter((key) => failed.includes(key))).toEqual([])
    await changed(host, 'checkout', 'boards')
    expect(keys()).toEqual(now)
  })
  it('is seen on its way by who comes later', async () => {
    await canvas({ ...missing, browser: { state: 'installing', progress: 0.1 } })
    expect(notice('detail')).toBe('10% so far. It goes on when you leave.')
  })
  it('isn’t offered before it is known whether it is on its way', async () => {
    const hold = new Held(['canvas::pictures'])
    const w = only(checkout('calm'), { ...missing, browser: { state: 'installing', progress: 0.1 } })
    host = await app(w, { env: PHONE, hold })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    // With the button in it.
    expect([called(host, 'canvas::pictures').length, has('no-pictures')]).toEqual([1, false])
    await hold.let(host, 'canvas::pictures')
    expect(notice('detail')).toBe('10% so far. It goes on when you leave.')
  })
  it('isn’t offered by a question that failed after another one was answered', async () => {
    const hold = new Held(['canvas::pictures'])
    const w = only(checkout('calm'), { ...missing, browser: { state: 'installing', progress: 0.1 } })
    host = await app(w, { env: PHONE, hold })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    expect(called(host, 'canvas::pictures')).toHaveLength(2)
    await hold.letLast(host, 'canvas::pictures')
    await hold.fail(host, 'canvas::pictures')
    // On both of the pages that asked.
    const says = host.findAll('no-pictures').map((n) => n.props?.headline)
    expect(says).toEqual(Array(2).fill('Getting the browser that draws the pictures'))
    expect(has('install')).toBe(false)
    // And it is followed on.
    await host.tick(2100)
    expect(called(host, 'canvas::pictures').length).toBeGreaterThan(2)
  })
  it('is offered when nobody can say how it is', async () => {
    await canvas({ ...missing, broken: { 'canvas::pictures': { code: 'timeout', message: 'x' } } })
    expect(has('no-pictures')).toBe(true)
    expect(notice('headline')).toBe('The screens have no pictures yet')
    expect(text('install')).toBe('Install it')
  })
  it('says why it didn’t come, and tries again', async () => {
    const w = await canvas(missing)
    await host.press('install')
    w.browser = { state: 'missing', why: 'the disk is full' }
    await host.tick(2100)
    expect(notice('detail')).toBe(
      'The browser couldn’t be installed. See that the engine has room and the internet, then try again.',
    )
    expect(text('install')).toBe('Try again')
  })
  it('isn’t offered where it wouldn’t help', async () => {
    await canvas({ ...missing, browser: { state: 'off', why: 'the browser worker isn’t there' } })
    expect(has('install')).toBe(false)
    expect(notice('detail')).toBe('The engine can’t install a browser by itself. Install Chrome on its computer.')
  })
  it('is looked for again when a look fails', async () => {
    const w = await canvas(missing)
    await host.press('install')
    w.broken = { 'canvas::pictures': { code: 'timeout', message: 'x' } }
    await host.tick(2100)
    w.broken = {}
    w.browser = { state: 'ready' }
    w.noPictures = undefined
    await host.tick(2100)
    await changed(host, 'checkout', 'pictures')
    expect(has('no-pictures')).toBe(false)
  })
})
