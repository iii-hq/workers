import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  type AppPicture,
  answerForServer,
  appPictureState,
  hideServer,
  isAnotherServer,
  requestAppPicture,
  resetAppPictures,
  takesBack,
} from './app-pictures'
import {
  capabilitiesFromCatalog,
  setChatCapabilitiesForTests,
} from './chat-capabilities'

const call = vi.fn()
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))

const beds = {
  sessionId: 's1',
  entryId: 'e1',
  functionId: 'mcp::garden::beds',
  dark: true,
}
const picture = { server: 'garden', reason: 'too_slow' }
let kept: Record<string, unknown>
const asked = (id: string) => call.mock.calls.filter(([f]) => f === id)

beforeEach(() => {
  resetAppPictures()
  kept = {}
  call.mockReset()
  call.mockImplementation(async (id: string) =>
    id === 'harness::app::pictures' ? { pictures: kept } : picture,
  )
  setChatCapabilitiesForTests({
    appPictures: true,
    appTools: ['mcp::garden::beds'],
  })
})

describe('asking for a picture', () => {
  it('draws a call once, whoever shows it', async () => {
    await Promise.all([requestAppPicture(beds), requestAppPicture(beds)])
    await requestAppPicture(beds)
    expect(asked('harness::app::pictures')).toHaveLength(1)
    expect(asked('harness::app::picture')).toHaveLength(1)
    expect(asked('harness::app::picture')[0][1]).toEqual({
      session_id: 's1',
      entry_id: 'e1',
      dark: true,
      again: false,
    })
  })

  it('takes a kept one, also when its server is gone', async () => {
    kept = { e1: picture }
    setChatCapabilitiesForTests({ appPictures: true, appTools: [] })
    await requestAppPicture(beds)
    expect(asked('harness::app::picture')).toHaveLength(0)
    await requestAppPicture({ ...beds, again: true })
    expect(asked('harness::app::picture')).toHaveLength(1)
  })

  it('can be asked for again after nobody answered', async () => {
    const phase = () => appPictureState('s1', 'e1').phase
    call.mockImplementation(async (id: string) => {
      if (id === 'harness::app::pictures') return { pictures: {} }
      throw new Error('the harness is away')
    })
    await requestAppPicture(beds)
    expect(phase()).toBe('failed')
    call.mockResolvedValue(picture)
    await requestAppPicture({ ...beds, again: true })
    expect(phase()).toBe('done')
  })

  it('asks for no tool that brings no app', async () => {
    await requestAppPicture({ ...beds, functionId: 'mcp::garden::rain' })
    expect(asked('harness::app::picture')).toHaveLength(0)
  })
})

describe('a server that is another one now', () => {
  const changed: AppPicture = {
    server: 'garden',
    namespace: 'default',
    reason: 'server_changed',
    changed: { identity: 'two', read: true },
  }
  const wait = async () => {
    call.mockImplementation(async (id: string) =>
      id === 'harness::app::pictures' ? { pictures: {} } : changed,
    )
    await requestAppPicture(beds)
    await requestAppPicture({ ...beds, entryId: 'e2' })
    call.mockClear()
  }

  it('gets the yes the person gave, and draws nothing by itself', async () => {
    await wait()
    await answerForServer(changed, 'show')
    expect(asked('harness::app::choose')[0][1]).toEqual({
      server: 'garden',
      namespace: 'default',
      choice: 'show',
      identity: 'two',
    })
    // Shown again, it is only offered. Asked for, it is drawn.
    await requestAppPicture({ ...beds, entryId: 'e2' })
    expect(asked('harness::app::picture')).toHaveLength(0)
    await requestAppPicture({ ...beds, entryId: 'e2', again: true })
    expect(asked('harness::app::picture')).toHaveLength(1)
  })

  it('keeps its line when the answer was not saved', async () => {
    await wait()
    call.mockRejectedValueOnce(new Error('changed_again'))
    await expect(answerForServer(changed, 'show')).rejects.toThrow()
    await requestAppPicture(beds)
    expect(asked('harness::app::picture')).toHaveLength(0)
  })
})

it('knows a yes that was meant for another server', () => {
  // As the engine hands a handler's refusal on.
  const refused = (code: string) => ({
    code: 'invocation_failed',
    message: `handler error: {"code":"${code}","message":"no"}`,
  })
  expect(isAnotherServer(refused('changed_again'))).toBe(true)
  expect(isAnotherServer(refused('unread'))).toBe(false)
  expect(isAnotherServer(undefined)).toBe(false)
})

describe("a server whose apps the person doesn't want", () => {
  const app = { ...picture, namespace: 'default' } as AppPicture
  const undone = async (row: Record<string, unknown>) => {
    call.mockResolvedValueOnce({
      servers: [
        { server: 'garden', namespace: 'laptop', choice: 'show' },
        { server: 'garden', namespace: 'default', identity: 'one', ...row },
      ],
    })
    await hideServer(app)
    // Another picture of the same server can undo it, one of another can't.
    expect(takesBack({ ...app, namespace: 'laptop' })).toBeUndefined()
    await takesBack({ ...app, reason: 'empty' })?.()
    expect(takesBack(app)).toBeUndefined()
    return asked('harness::app::choose').map(([, sent]) => sent)
  }
  const of = { server: 'garden', namespace: 'default' }

  it('gets back what was there before', async () => {
    expect(await undone({ changed: false })).toEqual([
      { ...of, choice: 'dont_show', identity: undefined },
      { ...of, choice: null, identity: 'one' },
    ])
    call.mockClear()
    const [, back] = await undone({ changed: false, choice: 'show' })
    expect(back).toEqual({ ...of, choice: 'show', identity: 'one' })
  })

  it('shows again after an undo, also when it was hidden before', async () => {
    const [, back] = await undone({ changed: false, choice: 'dont_show' })
    expect(back.choice).toBeNull()
  })

  it('has nothing to undo once an app of it shows again', async () => {
    call.mockImplementation(async (id: string) =>
      id === 'harness::app::pictures'
        ? { pictures: {} }
        : id === 'harness::app::servers'
          ? { servers: [] }
          : { ...app },
    )
    await hideServer(app)
    await requestAppPicture(beds)
    expect(takesBack(app)).toBeUndefined()

    // A picture that was on its way when the person said no changes nothing.
    let answer = (_: unknown) => {}
    const drawing = new Promise((resolve) => {
      answer = resolve
    })
    call.mockImplementation(async (id: string) =>
      id === 'harness::app::picture' ? drawing : { servers: [] },
    )
    const asks = requestAppPicture({ ...beds, entryId: 'e3' })
    await vi.waitFor(() =>
      expect(asked('harness::app::picture')).toHaveLength(2),
    )
    await hideServer(app)
    answer({ ...app })
    await asks
    expect(takesBack(app)).toBeDefined()
  })

  it('gets no yes by an undo when it is another one now', async () => {
    const [, back] = await undone({ changed: true, choice: 'show' })
    expect(back.choice).toBeNull()
  })
})

describe('the tools that bring an app', () => {
  it('are the ones of MCP servers whose metadata names a page', () => {
    const tool = (function_id: string, resourceUri: unknown) => ({
      function_id,
      metadata: { ui: { resourceUri } },
    })
    const caps = capabilitiesFromCatalog({
      functions: [
        { function_id: 'harness::app::picture' },
        tool('mcp::garden::beds', 'ui://garden/beds.html'),
        tool('mcp::garden::rain', 'https://acme.test/'),
        tool('shell::exec', 'ui://garden/beds.html'),
        { function_id: 'mcp::garden::plain' },
        null,
      ],
    })
    expect(caps.appPictures).toBe(true)
    expect(caps.appTools).toEqual(['mcp::garden::beds'])
  })
})
