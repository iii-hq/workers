import { readFileSync } from 'node:fs'
import type { FunctionCallRenderer, Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import setup from '../page'
import { createSignInStore, neededSignIn, SIGN_IN_REQUIRED, type SignIns, signInNotice } from '../src/sign-in-call'
import type { Server } from '../src/types'
import { list, server, stdio } from './fixtures/servers'

vi.mock('@iii-dev/console-ui', () => ({
  Button: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
  StatusPanel: () => null,
  LiveRegion: () => null,
  useConfirm: () => ({ confirm: async () => false, dialog: null }),
}))
vi.mock('../src/McpServersPage', () => ({ McpServersPage: () => null }))

/** A failed call as the chat hands it over. */
const failed = (message: string, functionId = 'mcp::linear::save_issue') => ({
  id: 'call-1',
  role: 'function-call' as const,
  createdAt: 1,
  input: {},
  functionId,
  running: false,
  output: { error: { kind: 'function_error', message } } as unknown,
})

describe('neededSignIn', () => {
  it('names the server of a call that failed for want of a sign-in, whatever stands around the words', () => {
    expect(neededSignIn(failed(SIGN_IN_REQUIRED))).toBe('linear')
    expect(neededSignIn(failed(`handler error: ${SIGN_IN_REQUIRED}`, 'mcp::notion::resources::list'))).toBe('notion')
    expect(neededSignIn({ ...failed(''), output: { error: SIGN_IN_REQUIRED } })).toBe('linear')
  })

  it('leaves every other call to the console', () => {
    expect(neededSignIn(failed('rate limited by linear; retry after 5'))).toBeNull()
    expect(neededSignIn({ ...failed(SIGN_IN_REQUIRED), running: true })).toBeNull()
    expect(neededSignIn({ ...failed(''), output: { content: [{ type: 'text', text: SIGN_IN_REQUIRED }] } })).toBeNull()
    expect(neededSignIn({ ...failed(''), output: undefined })).toBeNull()
    expect(neededSignIn(failed(SIGN_IN_REQUIRED, 'web::fetch'))).toBeNull()
  })

  it('knows the words the worker says', () => {
    const rust = readFileSync(new URL('../../src/translate.rs', import.meta.url), 'utf8')
    expect(rust).toContain(`"${SIGN_IN_REQUIRED}"`)
  })
})

describe('signInNotice', () => {
  const now = (state: Partial<Server>, more: Partial<SignIns> = {}): SignIns => ({
    servers: [stdio(), server(state)],
    asked: new Set(['linear']),
    waiting: new Set(),
    underWay: new Map(),
    ...more,
  })
  const said = (...args: Parameters<typeof now>) => {
    const notice = signInNotice('linear', 'call-1', now(...args))
    return notice.kind === 'over' ? notice.text : notice.kind
  }

  it('offers the sign-in while the server waits for one', () => {
    expect(said({ state: 'needs_login' })).toBe('needed')
    expect(said({ state: 'needs_login', manual: true })).toBe('needed')
  })

  it('offers it in one place, and not for a server another worker set up', () => {
    expect(said({ state: 'needs_login' }, { waiting: new Set(['call-1']) })).toContain('Another call in this chat')
    expect(said({ state: 'needs_login' }, { underWay: new Map([['linear', 'call-2']]) })).toContain('under way')
    expect(said({ state: 'needs_login' }, { underWay: new Map([['linear', 'call-1']]) })).toBe('needed')
    expect(said({ state: 'needs_login', manual: false })).toContain('The worker that set it up')
  })

  it('says what became of the server since', () => {
    expect(said({ state: 'ready' })).toBe("linear is signed in again. This call wasn't repeated.")
    expect(said({ state: 'disabled' })).toContain('turned off')
    expect(said({ state: 'connecting' })).toBe('Connecting to linear…')
    expect(said({ state: 'unavailable' })).toContain('another problem')
    expect(said({ name: 'other' })).toBe('linear is no longer configured.')
  })
})

/** The page script in a console whose one server is in `state`. */
async function open(state: Server['state']) {
  const at = { state, down: false }
  const calls: string[] = []
  let event = (_: unknown) => {}
  const registered = new Set<FunctionCallRenderer>()
  const listening = new Set<string>()
  const listens = (what: string) => {
    listening.add(what)
    return () => void listening.delete(what)
  }
  const host = {
    pages: { register: () => () => {} },
    functionCalls: {
      register: (renderer: FunctionCallRenderer) => {
        registered.add(renderer)
        return () => registered.delete(renderer)
      },
    },
    iii: {
      browserId: 'tab',
      on: (_: string, handler: typeof event) => {
        event = handler
        return listens('events')
      },
      observe: () => listens('observer'),
      addConnectionStateListener: (listener: (state: string) => void) => {
        listener('connected')
        return listens('connection')
      },
      call: async (id: string) => {
        calls.push(id)
        if (at.down) throw new Error('away')
        return list([server({ state: at.state })])
      },
    },
  }
  const dispose = setup(host as unknown as Host)
  const settle = () => new Promise((done) => setTimeout(done, 0))
  await settle()
  return {
    at,
    calls,
    registered,
    listening,
    dispose,
    tell: async (kind: string) => {
      event({ server: 'linear', kind })
      await settle()
    },
    drawn: () => [...registered].map((each) => renderToStaticMarkup(<>{each.tryRender(failed(SIGN_IN_REQUIRED))}</>)),
  }
}

describe('which call offers it', () => {
  const call = (id: string, createdAt: number, chat = 'one', name = 'linear') => ({ id, createdAt, chat, server: name })
  function store() {
    const at = { servers: [server({ state: 'needs_login' }), server({ name: 'notion', state: 'needs_login' })] }
    const answers: (() => void)[] = []
    let hang = false
    let event = (_: unknown) => {}
    const iii = {
      browserId: 'tab',
      on: (_: string, handler: typeof event) => {
        event = handler
        return () => {}
      },
      observe: () => () => {},
      addConnectionStateListener: () => () => {},
    }
    const made = createSignInStore(iii as unknown as Host['iii'], {
      listServers: async () => {
        const answer = list(at.servers)
        if (hang) await new Promise<void>((done) => answers.push(done))
        return answer
      },
    })
    const settle = () => new Promise((done) => setTimeout(done, 0))
    return {
      made,
      set: async (state: Partial<Server>) => {
        at.servers = [server(state), at.servers[1]]
        event({ server: 'linear', kind: 'login' })
        await settle()
      },
      hanging: (on: boolean) => {
        hang = on
      },
      answer: async () => {
        for (const done of answers.splice(0)) done()
        await settle()
      },
      offers: (id: string, name = 'linear') => signInNotice(name, id, made.get()).kind === 'needed',
    }
  }

  it('is the latest of its chat, for each server and in each chat', async () => {
    const at = store()
    await at.set({ state: 'needs_login' })
    const gone = [call('a', 1), call('b', 2), call('c', 1, 'two'), call('d', 1, 'one', 'notion')].map(at.made.show)
    expect(['a', 'b', 'c'].map((id) => at.offers(id))).toEqual([false, true, true])
    expect(at.offers('d', 'notion')).toBe(true)
    gone[1]()
    expect(at.offers('a')).toBe(true)
  })

  it('stays where somebody signs in, also when a later call fails', async () => {
    const at = store()
    await at.set({ state: 'needs_login' })
    at.made.show(call('a', 1))
    at.made.show(call('c', 1, 'two'))
    at.made.hold('linear', 'a')
    at.made.show(call('b', 2))
    expect(['a', 'b', 'c'].map((id) => at.offers(id))).toEqual([true, false, true])
    await at.set({ state: 'needs_login', login: { pending: true, expires_at: Date.now() + 60_000 } })
    expect(['a', 'b', 'c'].map((id) => at.offers(id))).toEqual([true, false, false])
    await at.set({ state: 'ready' })
    await at.set({ state: 'needs_login' })
    expect(['a', 'b', 'c'].map((id) => at.offers(id))).toEqual([false, true, true])
  })

  it('is every chat’s again when the sign-in ran out of time, which no event says', async () => {
    const at = store()
    at.made.show(call('a', 1))
    at.made.show(call('c', 1, 'two'))
    at.made.hold('linear', 'a')
    await at.set({ state: 'needs_login' })
    at.made.hold('linear', 'a')
    await at.set({ state: 'needs_login', login: { pending: true, expires_at: Date.now() + 40 } })
    expect(at.offers('c')).toBe(false)
    await vi.waitFor(() => expect(at.offers('c')).toBe(true))
  })

  it('stays the latest’s when the chat was open twice and one of them goes', async () => {
    const at = store()
    await at.set({ state: 'needs_login' })
    const second = [call('a', 1), call('b', 2)].map((each) => {
      at.made.show(each)
      return at.made.show(each)
    })
    at.made.hold('linear', 'a')
    for (const gone of second) gone()
    expect(['a', 'b'].map((id) => at.offers(id))).toEqual([true, false])
    // Outside a chat there is no other call to point at.
    at.made.show(call('t', 1, ''))
    at.made.show(call('u', 2, ''))
    expect(['t', 'u'].map((id) => at.offers(id))).toEqual([true, true])
  })

  it('is not held up by a read that hangs, nor set back by it', async () => {
    const at = store()
    at.hanging(true)
    await at.set({ state: 'needs_login' })
    at.hanging(false)
    await at.set({ state: 'ready' })
    expect(at.made.get().servers[0].state).toBe('ready')
    await at.answer()
    expect(at.made.get().servers[0].state).toBe('ready')
  })
})

describe('in the chat', () => {
  it('claims no call while no server wants a sign-in, and then only that server’s', async () => {
    const page = await open('ready')
    expect(page.registered.size).toBe(0)
    page.at.state = 'needs_login'
    await page.tell('state')
    expect(page.registered.size).toBe(1)
    const [renderer] = page.registered
    expect(renderer.isMatch('mcp::linear::save_issue')).toBe(true)
    expect(renderer.isMatch('mcp::notion::search')).toBe(false)
    expect(renderer.isMatch('web::fetch')).toBe(false)
    expect(renderer.metadata?.display).toBe(true)
    expect(renderer.tryRender(failed('rate limited'))).toBeNull()
  })

  it('draws the sign-in and follows the server', async () => {
    const page = await open('needs_login')
    expect(page.drawn()[0]).toContain('linear needs a sign-in before agents can use it.')
    expect(page.drawn()[0]).toContain('Sign in')
    expect(page.drawn()[0]).toContain('Turn off')
    page.at.state = 'ready'
    await page.tell('login')
    expect(page.drawn()[0]).toContain('signed in again')
    expect(page.drawn()[0]).not.toContain('<button')
  })

  it('keeps what it knew when a read fails, and doesn’t read for a line of a log', async () => {
    const page = await open('needs_login')
    page.at.down = true
    await page.tell('state')
    expect(page.drawn()[0]).toContain('Sign in')
    expect(new Set(page.calls)).toEqual(new Set(['mcp-client::servers::list']))
    const before = page.calls.length
    await page.tell('stderr')
    expect(page.calls).toHaveLength(before)
  })

  it('leaves nothing behind when the script goes', async () => {
    const page = await open('needs_login')
    expect(page.listening.size).toBe(3)
    page.dispose()
    expect(page.registered.size).toBe(0)
    expect(page.listening.size).toBe(0)
  })
})
