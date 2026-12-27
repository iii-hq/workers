import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  followServers,
  localPort,
  noteBrowserLocalhost,
  resetServers,
  runningServers,
} from './running-servers'

const server = (port: number, more = {}) => ({
  id: `s${port}`,
  port,
  url: `http://localhost:${port}`,
  name: 'vite',
  ...more,
})
const answer = (read_at_ms: number, ports: number[], more = {}) => ({
  servers: ports.map((port) => server(port)),
  supported: true,
  read_at_ms,
  localhost: 'here',
  ...more,
})

/** An `ide` worker whose list the test hands out, and whose event it sends. */
function worker() {
  const asked: { resolve: (value: unknown) => void; reject: (error: Error) => void }[] = []
  let handler = (_: unknown) => {}
  const offs = { handler: vi.fn(), observer: vi.fn() }
  const iii = {
    browserId: 'b',
    call: vi.fn(() => new Promise((resolve, reject) => asked.push({ resolve, reject }))),
    on: vi.fn((_: string, given: (payload: unknown) => void) => {
      handler = given
      return offs.handler
    }),
    observe: vi.fn(() => offs.observer),
  }
  return { iii: iii as never, raw: iii, asked, event: (payload: unknown) => handler(payload), offs }
}
const settled = () => new Promise((resolve) => setTimeout(resolve))
const ports = () => runningServers()?.map((s) => s.port) ?? null
const chats = () => runningServers()?.map((s) => s.session_id ?? null) ?? null

beforeEach(() => {
  resetServers()
  noteBrowserLocalhost('here')
})

describe('the list of running servers', () => {
  it('is what the event says, with the chats the list knows', async () => {
    const { iii, raw, asked, event } = worker()
    followServers(iii)
    expect(raw.call).toHaveBeenCalledWith('shell::servers::list', { all: true })
    expect(raw.observe).toHaveBeenCalledWith(
      { function_id: 'shell::servers::on-changed', args: { all: true } },
      'iii::browser-ui::servers::b',
    )
    asked[0].resolve({ ...answer(1, []), servers: [server(5173, { session_id: 'A' })] })
    await settled()
    expect(ports()).toEqual([5173])
    event(answer(2, [5173]))
    expect(chats()).toEqual(['A'])
    // Nobody new: nothing to ask.
    expect(asked).toHaveLength(1)
    event(answer(3, [3000, 5173]))
    expect(ports()).toEqual([3000, 5173])
    expect(chats()).toEqual([null, 'A'])
    asked[1].resolve({ ...answer(4, []), servers: [server(3000, { session_id: 'B' })] })
    await settled()
    expect(chats()).toEqual(['B', 'A'])
  })

  it('keeps a server that the list missed for a moment', async () => {
    const { iii, asked, event } = worker()
    followServers(iii)
    event(answer(1, [5173]))
    // It was restarting itself. The event waits for a second look and says
    // nothing, so nothing else would bring it back.
    for (const { resolve } of asked) resolve(answer(2, []))
    await settled()
    expect(ports()).toEqual([5173])
  })

  it('keeps a server whose list fails', async () => {
    const { iii, asked, event } = worker()
    followServers(iii)
    event(answer(1, []))
    event(answer(2, [5173]))
    for (const { reject } of asked) reject(new Error('timeout'))
    await settled()
    expect(ports()).toEqual([5173])
  })

  it('keeps the event that was read last, whichever comes last', () => {
    const { iii, event } = worker()
    followServers(iii)
    event(answer(20, [3000]))
    event(answer(10, [5173]))
    expect(ports()).toEqual([3000])
  })

  it('is followed once for everybody, and not at all when nobody shows it', async () => {
    const { iii, raw, asked, event, offs } = worker()
    const first = followServers(iii)
    const second = followServers(iii)
    expect(raw.observe).toHaveBeenCalledTimes(1)
    first()
    first()
    expect(offs.observer).not.toHaveBeenCalled()
    second()
    expect(offs.observer).toHaveBeenCalledTimes(1)
    expect(offs.handler).toHaveBeenCalledTimes(1)
    // Too late for whoever asked.
    asked[0].resolve(answer(1, [5173]))
    event(answer(2, [5173]))
    await settled()
    expect(ports()).toBeNull()
  })

  it('is none unless both workers mean the same localhost', () => {
    const { iii, event } = worker()
    followServers(iii)
    event(answer(1, [5173], { localhost: 'elsewhere' }))
    expect(ports()).toBeNull()
    event(answer(2, [5173], { localhost: undefined }))
    expect(ports()).toBeNull()
    event(answer(3, [5173]))
    expect(ports()).toEqual([5173])
    // A browser worker that doesn't tell its own.
    noteBrowserLocalhost(null)
    expect(ports()).toBeNull()
  })

  it('is none where ports can’t be read, without the worker, or with an older one', async () => {
    const { iii, asked, event } = worker()
    followServers(iii)
    asked[0].reject(new Error('function_not_found'))
    await settled()
    expect(ports()).toBeNull()
    event(answer(1, [], { supported: false }))
    expect(ports()).toBeNull()
    event({ servers: 'none' })
    expect(ports()).toBeNull()
  })

  it('leaves out ports no browser opens a page from', () => {
    const { iii, event } = worker()
    followServers(iii)
    event(answer(1, [22, 53, 80, 5173, 6000, 8080]))
    expect(ports()).toEqual([80, 5173, 8080])
  })

  it('leaves out what it can’t open', () => {
    const { iii, event } = worker()
    followServers(iii)
    event({
      ...answer(1, []),
      servers: [server(5173), server(1, { url: 'javascript:alert(1)' }), { id: 'x' }],
    })
    expect(ports()).toEqual([5173])
  })
})

describe('the port of a page on this machine', () => {
  it('is known for every way to write localhost only', () => {
    expect(localPort('http://localhost:5173/a?b#c')).toBe(5173)
    expect(localPort('http://127.0.0.1:8080/')).toBe(8080)
    expect(localPort('http://0.0.0.0:8000/')).toBe(8000)
    expect(localPort('http://[::1]:4321/')).toBe(4321)
    expect(localPort('http://app.localhost/')).toBe(80)
    expect(localPort('https://localhost/')).toBe(443)
    expect(localPort('http://localhost.:5173/')).toBe(5173)
    expect(localPort('http://app.localhost.:5173/')).toBe(5173)
    expect(localPort('http://[::]:4321/')).toBe(4321)
    expect(localPort('http://[::ffff:127.0.0.1]:4321/')).toBe(4321)
    for (const url of [
      'https://pears.example/',
      'http://192.168.1.4:80/',
      'http://[::ffff:192.168.1.4]:80/',
      'about:blank',
      '',
    ])
      expect(localPort(url), url).toBeNull()
  })
})
