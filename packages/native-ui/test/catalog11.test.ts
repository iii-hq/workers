/** Catalogue 11 (the person's own files) in the SDK and the test host: the schema, then an app that asks for files and declares none of it. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { ERROR_CODES, LIMITS, METHOD } from '../src/generated/catalog'
import {
  type ChosenFile,
  createTestHost,
  HostError,
  type TestHost,
  type TestHostOptions,
} from '../src/testing/index.mjs'
import { fixture, pkg } from './helpers'

const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
const PIECE = LIMITS.fileChunkBytes

/** What the app's function got, `data` as how many bytes it is. */
type Got = Record<string, unknown> & { data: number }
const TO = {
  fn: 'demo::add',
  args: { upload: 'u1', name: '$name', data: '$data', offset: '$offset', more: '$more' },
}

interface Asked {
  options?: unknown
  to?: unknown
  /** What the worker's function does with each piece; it answers how many it has by default. */
  add?: (got: Got, host: TestHost) => unknown
}

/** The app with its page there, and every piece its function got. */
async function app({ options, to = TO, add }: Asked = {}, more: Partial<TestHostOptions> = {}) {
  const got: Got[] = []
  const h = await createTestHost({
    bundle: await fixture('files11'),
    calls: {
      'demo::look': () => null,
      'demo::add': (payload, host) => {
        const { data, ...rest } = payload as { data: string }
        const piece = { ...rest, data: Buffer.from(data ?? '', 'base64').length }
        got.push(piece)
        return add ? add(piece, host) : { have: got.length }
      },
    },
    ...more,
  })
  await h.mount('root', { ...(options === undefined ? {} : { options }), to } as never)
  return { h, got }
}

const lines = (h: TestHost) => ((h.prop('log', 'text') as string) || '').split('\n').filter(Boolean)
const last = (h: TestHost) => lines(h).at(-1)
const asked = (h: TestHost, method: string) => h.requests.filter((r) => r.method === method).map((r) => r.args)
const picked = (h: TestHost) => {
  const line = lines(h)
    .filter((l) => l.startsWith('picked '))
    .at(-1)
  return JSON.parse(line?.slice('picked '.length) ?? 'null')
}
/** The app with these files chosen. */
async function having(files: ChosenFile[], how: Asked = {}, more: Partial<TestHostOptions> = {}) {
  const { h, got } = await app({ options: { max: 20 }, ...how }, more)
  h.files.next(files)
  await h.press('pick')
  return { h, got }
}
const PNG = `data:image/png;base64,${Buffer.from('a small picture').toString('base64')}`

describe('what catalogue 11 adds to the schema', () => {
  it('three requests after the storage, their limits, an error and why a file is refused', () => {
    expect(catalog.catalogVersion).toBeGreaterThanOrEqual(11)
    expect([METHOD.filesPick, METHOD.filesSend, METHOD.filesDrop]).toEqual([44, 45, 46])
    expect(LIMITS).toMatchObject({
      maxFilesPicked: 20,
      maxFilesKept: 40,
      maxFilesKeptBytes: 1024 ** 3,
      maxFilePreviewBytes: 48 * 1024,
      filePreviewPx: 320,
      maxFileBytes: 100 * 1024 ** 2,
      fileChunkBytes: 768 * 1024,
    })
    expect(ERROR_CODES.at(-1)).toBe('unreadable')
    expect(catalog.enums.fileRefused).toEqual(['too_many', 'type', 'too_big', 'unreadable'])
  })

  it('takes none of the numbers a method had', () => {
    const methods = catalog.protocol.requests.map((r: { method: number }) => r.method)
    expect(new Set(methods).size).toBe(methods.length)
    expect(methods).toEqual([...methods].sort((a, b) => a - b))
  })

  it('names only rules and limits that are there', () => {
    const files = catalog.protocol.requests.filter((r: { name: string }) => r.name.startsWith('files'))
    const text = JSON.stringify([catalog.media.files, catalog.media.pieces, files])
    for (const [, key] of text.matchAll(/limits\.(\w+)/g)) expect(LIMITS, key).toHaveProperty(key)
    for (const [, key] of text.matchAll(/media\.(\w+)/g)) expect(catalog.media, key).toHaveProperty(key)
    for (const [, key] of text.matchAll(/enums\.(\w+)/g)) expect(catalog.enums, key).toHaveProperty(key)
  })
})

describe('iii.files.pick', () => {
  it('is there for an app that declares nothing, in an iii app that draws 11, and nobody warns it', async () => {
    const { h } = await having([{ name: 'a.txt', bytes: 'hello' }])
    expect(h.ready?.catalog).toBe(1)
    expect(picked(h)).toEqual({ files: [{ id: 1, name: 'a.txt', mime: 'text/plain', size: 5 }], refused: [] })
    expect(h.logs.filter((l) => l.level === 'warn' || l.level === 'error')).toEqual([])
  })

  it.each([
    1, 5, 9, 10,
  ])('is refused by the SDK itself where the iii app draws %i, and nothing is asked', async (draws) => {
    const { h } = await app({}, { catalog: draws })
    h.files.next([{ name: 'a.txt', bytes: 'hello' }])
    await h.press('pick')
    expect(lines(h)).toEqual(['pick unsupported'])
    expect(asked(h, 'filesPick')).toEqual([])
  })

  it('is no request that an older host knows', async () => {
    const { h } = await app({}, { catalog: 9, rawRequests: true })
    for (const method of [METHOD.filesPick, METHOD.filesSend, METHOD.filesDrop]) {
      expect(await raw(h, method, { id: 1 })).toMatch(/^unsupported/)
    }
  })

  it('asks for what the app said, and for no more than there is', async () => {
    const { h } = await app({ options: { accept: ['image/*'], max: 99, maxBytes: 1e12, preview: true } })
    await h.press('pick')
    const { h: least } = await app({ options: { max: 0, maxBytes: -5 } })
    await least.press('pick')
    const { h: none } = await app()
    await none.press('pick')
    expect([h, least, none].flatMap((host) => asked(host, 'filesPick'))).toEqual([
      { accept: ['image/*'], max: 20, maxBytes: 100 * 1024 ** 2, preview: true },
      { max: 1, maxBytes: 1 },
      {},
    ])
  })

  it('answers with nothing, and no error, when nothing was chosen', async () => {
    const { h } = await app()
    h.files.next([])
    await h.press('pick')
    // Nor when the test says nothing.
    await h.press('pick')
    expect(lines(h)).toEqual(Array(2).fill('picked {"files":[],"refused":[]}'))
  })

  it('tells of a picture its size, and its small picture only when that was asked for', async () => {
    const photo = { name: '/DCIM/beach.JPG', size: 9000, width: 4032, height: 3024, preview: PNG }
    const { h } = await having([photo, { ...photo, name: 'a.txt' }])
    const told = { mime: 'image/jpeg', size: 9000, width: 4032, height: 3024 }
    expect(picked(h).files).toEqual([
      { id: 1, name: 'beach.JPG', ...told },
      { id: 2, name: 'a.txt', mime: 'text/plain', size: 9000 },
    ])
    const { h: asks } = await having([photo], { options: { preview: true } })
    expect(picked(asks).files).toEqual([{ id: 1, name: 'beach.JPG', ...told, preview: PNG }])
  })

  it('says of each file that is refused why, in the order chosen', async () => {
    const { h } = await having(
      [
        { name: 'a.txt', bytes: 'a' },
        { name: 'b.png', size: 6 },
        { name: 'c.png', size: 5 },
        { name: 'd.png', unreadable: true },
        { name: 'e.png', size: 1 },
      ],
      { options: { accept: ['.PNG'], max: 4, maxBytes: 5 } },
    )
    expect(picked(h)).toEqual({
      files: [{ id: 1, name: 'c.png', mime: 'image/png', size: 5 }],
      refused: [
        { name: 'a.txt', why: 'type' },
        { name: 'b.png', why: 'too_big' },
        { name: 'd.png', why: 'unreadable' },
        { name: 'e.png', why: 'too_many' },
      ],
    })
  })

  it('tells of a hundred that are refused at most', async () => {
    const { h } = await having(Array.from({ length: 300 }, (_, i) => ({ name: `${i}.txt`, size: 1 })))
    const { files, refused } = picked(h)
    expect([files.length, refused.length, refused.at(-1)]).toEqual([20, 100, { name: '119.txt', why: 'too_many' }])
  })

  it('gives a file without a name one of the moment, in the time of the device', async () => {
    const more = { now: Date.parse('2026-12-30T17:05:09Z'), env: { timeZone: 'America/Sao_Paulo' } }
    const { h } = await having([{ mime: 'image/jpeg', size: 1 }, { mime: 'video/mp4', size: 1 }, { size: 1 }], {}, more)
    expect(picked(h).files.map((f: { name: string }) => f.name)).toEqual([
      'Photo 2026-12-30 at 14.05.09.jpg',
      'Video 2026-12-30 at 14.05.09.mp4',
      'File 2026-12-30 at 14.05.09',
    ])
  })

  it('fails with invalid for an accept it can not read, and that leaves the touch', async () => {
    const { h } = await app({ options: { accept: ['pdf'] } }, { rawRequests: true })
    await h.press('pick')
    expect(last(h)).toBe('pick invalid')
    expect(await raw(h, METHOD.filesPick, {})).toBe('{"files":[],"refused":[]}')
  })

  it('needs a touch of the last 5 s that nothing used, and uses it up whatever is chosen', async () => {
    const { h } = await app({}, { rawRequests: true })
    expect(await raw(h, METHOD.filesPick, {})).toMatch(/^forbidden/)
    await h.press('touch')
    await h.tick(5000)
    expect(await raw(h, METHOD.filesPick, {})).toBe('{"files":[],"refused":[]}')
    expect(await raw(h, METHOD.filesPick, {})).toMatch(/^forbidden/)
    await h.press('touch')
    await h.tick(5001)
    expect(await raw(h, METHOD.filesPick, {})).toMatch(/^forbidden/)
  })

  it('is busy while the person is choosing, and that leaves the touch for the one after', async () => {
    const { h } = await app()
    let choose = (_: ChosenFile[]) => {}
    h.files.next(
      new Promise((done) => {
        choose = done
      }),
    )
    await h.press('pick')
    expect(h.files.open).toBe(true)
    await h.press('pick')
    expect(lines(h)).toEqual(['pick busy'])
    choose([{ name: 'a.txt', bytes: 'hello' }])
    await h.settle()
    expect(picked(h).files).toHaveLength(1)
    expect(h.files.open).toBe(false)
  })

  it('goes with its page: nothing was chosen, and what is chosen later is forgotten', async () => {
    const { h } = await app()
    let choose = (_: ChosenFile[]) => {}
    h.files.next(
      new Promise((done) => {
        choose = done
      }),
    )
    await h.press('pick')
    await h.press('leave')
    await h.back()
    expect(lines(h)).toEqual(['picked {"files":[],"refused":[]}'])
    // The system's picker is still there.
    await h.press('pick')
    expect(last(h)).toBe('pick busy')
    choose([{ name: 'a.txt', bytes: 'hello' }])
    await h.settle()
    expect(lines(h)).toHaveLength(2)
    expect(h.files.kept).toEqual([])
    await h.press('pick')
    expect(last(h)).toBe('picked {"files":[],"refused":[]}')
  })

  it('goes with its page as well when the test itself opens another', async () => {
    const { h } = await app()
    let choose = (_: ChosenFile[]) => {}
    h.files.next(
      new Promise((done) => {
        choose = done
      }),
    )
    await h.press('pick')
    const other = await h.mount('other')
    // It ended as the page was covered, before the other one goes.
    choose([{ name: 'a.txt', bytes: 'hello' }])
    await h.settle()
    expect(h.files.kept).toEqual([])
    await h.unmount(other)
    expect(lines(h)).toEqual(['picked {"files":[],"refused":[]}'])
  })

  it('is forbidden from a widget', async () => {
    const h = await createTestHost({ bundle: await fixture('files11') })
    await h.mountWidget('ask')
    await h.press('widget-pick')
    expect(h.prop('widget-log', 'text')).toBe('pick forbidden')
  })

  it('is forbidden from a widget with a page of the app open, too', async () => {
    const { h } = await app()
    await h.mountWidget('ask')
    await h.press('widget-pick')
    expect(h.prop('widget-log', 'text')).toBe('pick forbidden')
    h.files.next([{ name: 'a.txt', bytes: 'hello' }])
    await h.press('pick')
    expect(h.files.kept).toHaveLength(1)
  })

  it('answers quota, and keeps none of them, when the app keeps too many', async () => {
    const some = (n: number) => Array.from({ length: n }, () => ({ name: 'a.txt', size: 1 }))
    const { h } = await having(some(20))
    h.files.next(some(19))
    await h.press('pick')
    expect(h.files.kept).toHaveLength(39)
    h.files.next(some(2))
    await h.press('pick')
    expect(last(h)).toBe('pick quota')
    expect(h.files.kept).toHaveLength(39)
    h.files.next(some(1))
    await h.press('pick')
    expect(h.files.kept).toHaveLength(40)
    const big = await having(Array.from({ length: 11 }, () => ({ name: 'a.bin', size: 100 * 1024 ** 2 })))
    expect(last(big.h)).toBe('pick quota')
    expect(big.h.files.kept).toEqual([])
  })
})

/** What the host answers to a request that the SDK didn't look at: its value as JSON, or the code of its error. */
async function raw(h: TestHost, method: number, args: unknown): Promise<string> {
  const reqId = h.requests.length
  await h.emitObserved('demo::raw', { method, args } as never)
  const answers = h.toVm.flatMap((m) => JSON.parse(m) as [number, number, number, unknown][]).filter(([c]) => c === 8)
  const [, , ok, value] = answers.filter(([, id]) => id === h.requests[reqId].reqId).at(-1) ?? []
  if (ok) return JSON.stringify(value)
  if (value === undefined) return 'nothing yet'
  const { code, message } = value as { code: string; message: string }
  return `${code}: ${message}`
}

describe('PickedFile.sendTo', () => {
  it('has the worker get the bytes, typed values beside them, and says what it answered', async () => {
    const to = { fn: 'demo::add', args: { to: { room: 'r1', files: [{ data: '$data', w: '$width', last: '$last' }] } } }
    const seen: unknown[] = []
    const calls = { 'demo::add': (payload: unknown) => void seen.push(payload) }
    const { h } = await having([{ name: 'a.txt', bytes: 'hello' }], { to }, { calls })
    await h.press('send-0')
    expect(seen).toEqual([{ to: { room: 'r1', files: [{ data: 'aGVsbG8=', last: true }] } }])
    expect(lines(h).slice(1)).toEqual(['1 at 1', '1 null'])
    expect(h.files.kept).toEqual([])
  })

  it('sends a large file in pieces of 768 KiB, in order, and answers what came for the last', async () => {
    const { h, got } = await having([{ name: 'a.bin', size: 2 * PIECE + 1 }])
    await h.press('send-0')
    expect(got).toEqual([
      { upload: 'u1', name: 'a.bin', offset: 0, more: true, data: PIECE },
      { upload: 'u1', name: 'a.bin', offset: PIECE, more: true, data: PIECE },
      { upload: 'u1', name: 'a.bin', offset: 2 * PIECE, more: false, data: 1 },
    ])
    expect(lines(h).slice(1)).toEqual(['1 at 1', '1 {"have":3}'])
  })

  it('sends an empty file as one piece of nothing', async () => {
    const { h, got } = await having([{ name: 'a.txt', bytes: '' }])
    await h.press('send-0')
    expect(got).toEqual([{ upload: 'u1', name: 'a.txt', offset: 0, more: false, data: 0 }])
    expect(lines(h).slice(1)).toEqual(['1 at 1', '1 {"have":1}'])
  })

  it('says how far it is about once a second, and asks again from there', async () => {
    const { h, got } = await having([{ name: 'a.bin', size: 5 * PIECE }])
    h.files.pace = 400
    await h.press('send-0')
    await h.tick(1199)
    expect(lines(h)).toHaveLength(1)
    await h.tick(1)
    expect(last(h)).toBe('1 at 0.6')
    await h.tick(800)
    expect(lines(h).slice(1)).toEqual(['1 at 0.6', '1 at 1', '1 {"have":5}'])
    expect(asked(h, 'filesSend').map((a) => a.offset)).toEqual([0, 3 * PIECE])
    expect(got.map((g) => g.offset)).toEqual([0, 1, 2, 3, 4].map((n) => n * PIECE))
  })

  it('goes on when the page is left, and when onProgress stumbles', async () => {
    const { h, got } = await having([{ name: 'a.bin', size: 5 * PIECE }], { to: { ...TO, stumbles: true } })
    h.files.pace = 400
    await h.press('send-0')
    await h.press('leave')
    await h.tick(3000)
    expect(got).toHaveLength(5)
    await h.back()
    expect(last(h)).toBe('1 {"have":5}')
    expect(h.errors.map((e) => e.message)).toEqual(Array(2).fill(expect.stringContaining('onProgress stumbles')))
  })

  it.each([
    'connection_lost',
    'timeout',
    'not_connected',
  ])('goes on by itself after %s, a second later', async (code) => {
    const { h, got } = await having([{ name: 'a.bin', size: 3 * PIECE }])
    h.files.fail(code, { offset: PIECE, arrives: true })
    await h.press('send-0')
    expect(got.map((g) => g.offset)).toEqual([0, PIECE])
    await h.tick(999)
    expect(got).toHaveLength(2)
    await h.tick(1)
    // From the last place the app said: the pieces after it come twice.
    expect(got.map((g) => g.offset)).toEqual([0, PIECE, 0, PIECE, 2 * PIECE])
    expect(last(h)).toBe('1 {"have":5}')
  })

  it('tries three times in a row, 1, 2 and 4 s later, then says why; the next one goes on from what is there', async () => {
    const { h, got } = await having([{ name: 'a.bin', size: 5 * PIECE }])
    h.files.pace = 500
    await h.press('send-0')
    h.files.fail('not_connected', { offset: 2 * PIECE, times: 4 })
    await h.tick(1000)
    expect(last(h)).toBe('1 at 0.4')
    const sends = () => asked(h, 'filesSend').length
    for (const [ms, n] of [
      [999, 2],
      [1, 3],
      [1999, 3],
      [1, 4],
      [3999, 4],
    ]) {
      await h.tick(ms)
      expect([ms, sends()]).toEqual([ms, n])
    }
    expect(last(h)).toBe('1 at 0.4')
    await h.tick(1)
    expect([sends(), last(h)]).toEqual([5, '1 not_connected'])
    await h.press('send-0')
    await h.tick(2000)
    expect(asked(h, 'filesSend').at(-1)?.offset).toBe(4 * PIECE)
    expect(asked(h, 'filesSend')[5].offset).toBe(2 * PIECE)
    expect(got.map((g) => g.offset)).toEqual([0, 1, 2, 3, 4].map((n) => n * PIECE))
    expect(last(h)).toBe('1 {"have":5}')
  })

  it('begins again for another target: what one upload has is not in the other', async () => {
    const { h, got } = await having([{ name: 'a.bin', size: 3 * PIECE }])
    h.files.pace = 500
    await h.press('send-0')
    h.files.fail('chat/full', { offset: 2 * PIECE })
    await h.tick(1000)
    expect(lines(h).slice(-2)).toEqual([`1 at ${2 / 3}`, '1 chat/full'])
    // The app's next page says another upload.
    await h.mount('root', { to: { ...TO, args: { ...TO.args, upload: 'u2' } } } as never)
    await h.press(h.findAll('send-0').at(-1)?.id as number)
    await h.tick(2000)
    expect(got.map((g) => [g.upload, g.offset])).toEqual([
      ['u1', 0],
      ['u1', PIECE],
      ['u2', 0],
      ['u2', PIECE],
      ['u2', 2 * PIECE],
    ])
  })

  it('stops when the test host is disposed: no other piece reaches the function', async () => {
    let answer = (_: unknown) => {}
    const add = () =>
      new Promise((done) => {
        answer = done
      })
    const { h, got } = await having([{ name: 'a.bin', size: 2 * PIECE }], { add })
    // It waits for the function's answer.
    const pressed = h.press('send-0').catch(() => {})
    await new Promise((done) => setTimeout(done, 20))
    h.dispose()
    answer({ have: 1 })
    await pressed
    await new Promise((done) => setTimeout(done, 20))
    expect(got.map((g) => g.offset)).toEqual([0])
  })

  it('counts the three anew once a piece got through', async () => {
    const { h } = await having([{ name: 'a.bin', size: 2 * PIECE }])
    h.files.pace = 1000
    h.files.fail('timeout', { offset: 0, times: 3 })
    h.files.fail('timeout', { offset: PIECE, times: 3 })
    await h.press('send-0')
    await h.tick(20_000)
    expect(last(h)).toBe('1 {"have":2}')
  })

  it('does not try again what the worker refused, and a sendTo after it may', async () => {
    let full = true
    const add = () => {
      if (full) throw new HostError('chat/full', 'No room')
      return 'there'
    }
    const { h, got } = await having([{ name: 'a.txt', bytes: 'hello' }], { add })
    await h.press('send-0')
    await h.tick(10_000)
    expect(got).toHaveLength(1)
    expect(last(h)).toBe('1 chat/full')
    full = false
    await h.press('send-0')
    expect(last(h)).toBe('1 "there"')
  })

  it('gives a piece 60 s', async () => {
    const { h, got } = await having([{ name: 'a.txt', bytes: 'hello' }], { add: () => new Promise(() => {}) })
    await h.press('send-0')
    await h.tick(59_999)
    expect(h.pending.size).toBe(1)
    await h.tick(1)
    expect(h.pending.size).toBe(0)
    await h.tick(1000)
    expect(got).toHaveLength(2)
  })

  it('is invalid once it was all sent, and once it was dropped', async () => {
    const { h, got } = await having([
      { name: 'a.txt', bytes: 'hello' },
      { name: 'b.txt', bytes: 'hello' },
    ])
    await h.press('send-0')
    await h.press('send-0')
    expect(last(h)).toBe('1 invalid')
    await h.press('drop-1')
    await h.press('send-1')
    expect(last(h)).toBe('2 invalid')
    expect(got).toHaveLength(1)
  })

  it('is busy while it is being sent, also while it waits to go on', async () => {
    const { h, got } = await having([{ name: 'a.txt', bytes: 'hello' }])
    h.files.fail('connection_lost')
    h.files.pace = 100
    await h.press('send-0')
    await h.press('send-0')
    expect(last(h)).toBe('1 busy')
    await h.tick(500)
    await h.press('send-0')
    expect(lines(h).slice(1)).toEqual(['1 busy', '1 busy'])
    await h.tick(1000)
    expect(last(h)).toBe('1 {"have":1}')
    expect(got).toHaveLength(1)
  })

  it("goes only to the app's own namespace, and nothing leaves for another", async () => {
    const { h } = await having([{ name: 'a.txt', bytes: 'hello' }], { to: { fn: 'mail::send', args: {} } })
    await h.press('send-0')
    expect(last(h)).toBe('1 forbidden')
    expect(asked(h, 'filesSend')).toEqual([])
  })

  it('is unreadable when the file changed', async () => {
    const { h, got } = await having([{ name: 'a.txt', bytes: 'hello' }])
    h.files.change(1)
    await h.press('send-0')
    expect(last(h)).toBe('1 unreadable')
    expect(got).toEqual([])
  })

  it('sends two files at a time, and a third when one of them had its turn', async () => {
    const some = ['a', 'b', 'c'].map((name) => ({ name, size: 2 * PIECE }))
    const { h, got } = await having(some)
    h.files.pace = 600
    for (const at of [0, 1, 2]) await h.press(`send-${at}`)
    expect(got.map((g) => g.name)).toEqual(['a', 'b'])
    await h.tick(600)
    expect(got.map((g) => g.name)).toEqual(['a', 'b', 'a', 'b'])
    await h.tick(600)
    // It waited longer than a turn lasts: one piece goes all the same.
    expect(got.map((g) => g.name)).toEqual(['a', 'b', 'a', 'b', 'c'])
    await h.tick(1200)
    expect(got).toHaveLength(6)
    expect(lines(h).slice(-2)).toEqual(['3 at 1', '3 {"have":6}'])
  })
})

describe('PickedFile.drop', () => {
  it('ends it at once while a piece is on its way: cancelled, and no other leaves', async () => {
    const { h, got } = await having([{ name: 'a.bin', size: 5 * PIECE }])
    h.files.pace = 400
    await h.press('send-0')
    await h.tick(500)
    await h.press('drop-0')
    expect(last(h)).toBe('1 cancelled')
    await h.tick(60_000)
    expect(got).toHaveLength(2)
    expect(lines(h)).toHaveLength(2)
    expect(h.files.kept).toEqual([])
  })

  it('ends it at once while it waits to go on', async () => {
    const { h, got } = await having([{ name: 'a.txt', bytes: 'hello' }])
    h.files.fail('not_connected')
    await h.press('send-0')
    await h.press('drop-0')
    expect(last(h)).toBe('1 cancelled')
    await h.tick(10_000)
    expect(got).toEqual([])
    expect(asked(h, 'filesSend')).toHaveLength(1)
  })

  it('ends it at once when it was dropped before the lost connection was heard of', async () => {
    const { h, got } = await having([{ name: 'a.txt', bytes: 'hello' }])
    h.files.fail('not_connected')
    await Promise.all([h.press('send-0'), h.press('drop-0')])
    expect(last(h)).toBe('1 cancelled')
    await h.tick(10_000)
    expect(got).toEqual([])
    expect(asked(h, 'filesSend')).toHaveLength(1)
  })

  it('frees its place for a file that waits', async () => {
    const add = ({ name }: Got) => (name === 'c' ? 'there' : new Promise(() => {}))
    const { h, got } = await having(
      ['a', 'b', 'c'].map((name) => ({ name, size: 1 })),
      { add },
    )
    for (const at of [0, 1, 2]) await h.press(`send-${at}`)
    expect(got.map((g) => g.name)).toEqual(['a', 'b'])
    await h.press('drop-0')
    expect(last(h)).toBe('3 "there"')
  })

  it('takes a file that waits out of the line', async () => {
    const { h, got } = await having(['a', 'b', 'c'].map((name) => ({ name, size: 1 })))
    h.files.pace = 100
    for (const at of [0, 1, 2]) await h.press(`send-${at}`)
    await h.press('drop-2')
    expect(last(h)).toBe('3 cancelled')
    await h.tick(1000)
    expect(got.map((g) => g.name)).toEqual(['a', 'b'])
    expect(h.files.kept).toEqual([])
  })

  it('asks once, and is nothing for a file that was sent', async () => {
    const { h } = await having([{ name: 'a.txt', bytes: 'hello' }])
    await h.press('send-0')
    await h.press('drop-0')
    await h.press('drop-0')
    expect(asked(h, 'filesDrop')).toEqual([{ id: 1 }])
    expect(h.logs.filter((l) => l.level === 'warn')).toEqual([])
  })
})

describe('filesSend, for a script that asks by itself', () => {
  it('refuses what is no target, no file or no place in it', async () => {
    const { h } = await having([{ name: 'a.txt', bytes: 'hello' }], {}, { rawRequests: true })
    const to = { fn: 'demo::add', args: {} }
    const cases: [unknown, RegExp][] = [
      [{ id: 1, offset: 0 }, /^invalid/],
      [{ id: 1, offset: 0, to: { args: {} } }, /^invalid/],
      [{ id: 1, offset: 0, to: { fn: 'demo::add', args: [] } }, /^invalid/],
      [{ id: 1, offset: 0, to: { fn: 'demo::add', args: { a: '$data', b: ['$data'] } } }, /^invalid/],
      [{ id: 1, offset: 0, to: { fn: 'iii::kv::set', args: {} } }, /^forbidden/],
      [{ id: 7, offset: 0, to }, /^invalid/],
      [{ id: 1, offset: 5, to }, /^invalid/],
      [{ id: 1, offset: -1, to }, /^invalid/],
      [{ id: 1, offset: 0.5, to }, /^invalid/],
      [{ id: 1, to }, /^invalid/],
      [{ id: 1, offset: 4, to }, /^\{"sent":5,"answer":/],
      [{ id: 1, offset: 0, to }, /^invalid/],
    ]
    for (const [args, answer] of cases)
      expect(await raw(h, METHOD.filesSend, args), JSON.stringify(args)).toMatch(answer)
  })

  it('is busy while another of the same file has no answer', async () => {
    const { h, got } = await having([{ name: 'a.txt', bytes: 'hello' }], {}, { rawRequests: true })
    h.files.pace = 100
    const to = { fn: 'demo::add', args: {} }
    expect(await raw(h, METHOD.filesSend, { id: 1, offset: 0, to })).toBe('nothing yet')
    expect(await raw(h, METHOD.filesSend, { id: 1, offset: 0, to })).toMatch(/^busy/)
    await h.tick(100)
    expect(got).toHaveLength(1)
  })

  it.each([
    'message',
    'context',
  ])('begins with only a %s in sight as a call does, and goes on where it began', async (place) => {
    const some = ['a', 'b', 'c'].map((name) => ({ name, size: 2 * PIECE }))
    const { h, got } = await having(some, {}, { rawRequests: true })
    h.files.pace = 1000
    const send = async (id: number, offset: number, fn = 'demo::add') => {
      const said = await raw(h, METHOD.filesSend, { id, offset, to: { fn, args: { data: '$data' } } })
      if (said === 'nothing yet') await h.tick(1000)
      return said
    }
    if (place === 'context') await h.mountContext('near')
    else await h.mountMessage('kept', [{ fn: 'demo::put', input: {}, output: {}, state: 'done' }])
    expect(await send(1, 0)).toBe('nothing yet')
    await h.unmount(1)
    await h.tick(10_000)
    const before = got.length
    expect(await send(2, 0)).toMatch(
      /^forbidden: demo::add: a message or a widget of the Context calls by itself only what its reads names/,
    )
    // Nor from further on, nor the one that began to another place.
    expect(await send(2, PIECE)).toMatch(/^forbidden/)
    expect(await send(1, PIECE, 'demo::other')).toMatch(/^forbidden/)
    expect(got).toHaveLength(before)
    expect(await send(1, PIECE)).toBe('nothing yet')
    expect(h.toVm.at(-1)).toContain(`{"sent":${2 * PIECE},`)
    // What it reads, and a touch on it. It opens no dialog either way.
    expect(await send(3, 0, 'demo::look')).toBe('nothing yet')
    await h.press(`${place}-pick`)
    expect(h.files.open).toBe(false)
    expect(await send(2, 0)).toBe('nothing yet')
    await h.tick(5_000)
    expect(await send(2, PIECE, 'demo::other')).toMatch(/^forbidden/)
  })

  it('has no answer of the function until the last piece', async () => {
    const { h } = await having([{ name: 'a.bin', size: 2 * PIECE }], {}, { rawRequests: true })
    h.files.pace = 1000
    const to = { fn: 'demo::add', args: {} }
    expect(await raw(h, METHOD.filesSend, { id: 1, offset: 0, to })).toBe('nothing yet')
    await h.tick(1000)
    expect(h.toVm.at(-1)).toContain(`{"sent":${PIECE}}`)
    expect(await raw(h, METHOD.filesSend, { id: 1, offset: PIECE, to })).toBe('nothing yet')
    await h.tick(1000)
    expect(h.toVm.at(-1)).toContain(`{"sent":${2 * PIECE},"answer":{"have":2}}`)
  })
})

describe('what a test says of the files', () => {
  it('stops at a mistake', async () => {
    const { h } = await app()
    expect(() => h.files.next([{ name: 'a.txt' }])).toThrow(/bytes, or a size/)
    expect(() => h.files.next([{ name: 'a.txt', bytes: 'a', size: 1 }])).toThrow(/bytes, or a size/)
    expect(() => h.files.next([{ name: 'a.png', size: 1, preview: 'https://a.example/a.png' }])).toThrow(/preview/)
    const large = `data:image/jpeg;base64,${Buffer.alloc(LIMITS.maxFilePreviewBytes + 1).toString('base64')}`
    expect(() => h.files.next([{ name: 'a.png', size: 1, preview: large }])).toThrow(/at most 49152 bytes/)
    expect(() => h.files.change(3)).toThrow(/keeps no file 3/)
  })
})
