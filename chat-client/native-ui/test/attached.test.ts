import { describe, expect, test } from 'vitest'
import { message, open, world } from './fake'

type Host = Awaited<ReturnType<typeof open>>['host']
const PIECE = 768 * 1024

const tap = async (host: Host, tag: string) => {
  await host.press(tag)
  await host.tick(20)
}

/** Files, in "Add to the message". */
const choose = async (host: Host) => {
  await tap(host, 'attach')
  await tap(host, 'add-files')
}

/** A worker that joins the pieces as the real one does. */
function worker() {
  const files = new Map<string, { at: number; whole: boolean }>()
  const asked: Record<string, unknown>[] = []
  const add = (p: Record<string, any>) => {
    asked.push(p)
    const one = files.get(p.upload) ?? { at: 0, whole: false }
    files.set(p.upload, one)
    const { length } = Buffer.from(p.data, 'base64')
    if (p.offset > one.at) throw new Error('PART_MISSING: A part of this file did not arrive. Attach it again.')
    one.at = Math.max(one.at, p.offset + length)
    if (p.more) return { file: null }
    one.whole = true
    return { file: { id: `f-${p.name}`, name: p.name, mime: p.mime, size: one.at } }
  }
  return { asked, calls: { 'file::add': add } }
}

async function general(calls: Record<string, (p: any) => unknown>, max = 25 << 20) {
  const w = world()
  w.status = { ...w.status, max_file_bytes: max }
  w.messages = [message('a', 1, 'hello')]
  const opened = await open(w, {}, calls)
  await opened.host.itemPress('conversations', 'general')
  await opened.host.tick(20)
  return { ...opened, w }
}
const waiting = (host: Host) => host.findAll('how').map((n) => n.props?.text)

describe('files', () => {
  test('are sent as they are chosen, and go with the words', async () => {
    const { asked, calls } = worker()
    const { host, did } = await general(calls)
    expect(host.prop('send', 'enabled')).toBe(false)
    host.files.next([
      { name: 'store.png', bytes: 'png', width: 40, height: 30, preview: 'data:image/png;base64,AA' },
      { name: 'plan.pdf', size: PIECE + 10 },
    ])
    await choose(host)
    await host.tick(50)
    expect(waiting(host)).toEqual(['3 B', '768 KB'])
    expect(asked).toMatchObject([
      { conversation: 'general', name: 'store.png', mime: 'image/png', width: 40, height: 30, offset: 0, more: false },
      { name: 'plan.pdf', mime: 'application/pdf', offset: 0, more: true },
      { name: 'plan.pdf', offset: PIECE, more: false },
    ])
    // Without words, too.
    expect(host.prop('send', 'enabled')).toBe(true)
    await host.type('message', 'both of them')
    await tap(host, 'send')
    expect(did('message::send')).toMatchObject([{ text: 'both of them', files: ['f-store.png', 'f-plan.pdf'] }])
    expect(host.findAll('attached')).toEqual([])
    expect(host.files.kept).toEqual([])
  })

  test('stand two in a line of the field, and on a phone the second begins at its edge', async () => {
    const { host } = await general(worker().calls)
    host.files.next([
      { name: 'store.png', bytes: 'png' },
      { name: 'plan.pdf', bytes: 'pdf' },
    ])
    await choose(host)
    await host.tick(50)
    const cards = () =>
      host
        .findAll({ type: 'Card' })
        .filter((c) => /^attached-\d+$/.test(String(c.props?.testTag)))
        .map((c) => c.props?.width)
    expect(cards()).toEqual([224, 224])
    await host.env({ windowClass: 'wide', platform: 'web', width: 1368, height: 900 })
    await host.tick(20)
    // The field is 760 wide: its edge and room at each side take 22, and 8 are between the two.
    expect(cards()).toEqual([365, 365])
  })

  test('sent before they are there, the message waits for them', async () => {
    const { calls } = worker()
    const { host, did } = await general(calls)
    host.files.next([{ name: 'long.mov', size: 5 * PIECE }])
    host.files.pace = 1_000
    await choose(host)
    await host.tick(2_100)
    expect(waiting(host)).toEqual(['40% of 3.8 MB'])
    await tap(host, 'send')
    expect([did('message::send'), host.prop('send', 'enabled')]).toEqual([[], false])
    await host.type('message', 'the film')
    await host.tick(5_000)
    expect(did('message::send')).toMatchObject([{ text: 'the film', files: ['f-long.mov'] }])
  })

  test('a piece whose answer was lost comes again, and the file is whole', async () => {
    const { asked, calls } = worker()
    const { host } = await general(calls)
    host.files.next([{ name: 'plan.pdf', size: PIECE + 10 }])
    host.files.fail('connection_lost', { offset: PIECE, arrives: true })
    await choose(host)
    await host.tick(3_000)
    // From the last piece that the app knows is there.
    expect(asked.map((p) => p.offset)).toEqual([0, PIECE, 0, PIECE])
    expect(waiting(host)).toEqual(['768 KB'])
  })

  test('one that can not go holds the message until it is taken out', async () => {
    const { calls } = worker()
    const failing = {
      'file::add': (p: any) => {
        if (p.name === 'bad.zip') throw new Error('FILE_TOO_LARGE: A file has at most 25 MB.')
        return calls['file::add'](p)
      },
    }
    const { host, did } = await general(failing)
    host.files.next([
      { name: 'bad.zip', bytes: 'zip' },
      { name: 'good.txt', bytes: 'good' },
      { name: 'none.txt', bytes: '' },
    ])
    await choose(host)
    await host.tick(50)
    expect(waiting(host)).toEqual(['A file has at most 25 MB.', '4 B', 'This is empty'])
    expect(host.prop('send', 'enabled')).toBe(false)
    const ids = host
      .findAll({ type: 'Card' })
      .flatMap((c) => /^attached-(\d+)$/.exec(String(c.props?.testTag))?.[1] ?? [])
    await tap(host, `take-out-${ids[0]}`)
    await tap(host, `take-out-${ids[2]}`)
    expect(waiting(host)).toEqual(['4 B'])
    await tap(host, 'send')
    expect(did('message::send')).toMatchObject([{ text: '', files: ['f-good.txt'] }])
  })

  test('stay when the message could not go, and while another conversation is open', async () => {
    const { calls } = worker()
    const { host, w, did } = await general(calls)
    host.files.next([{ name: 'good.txt', bytes: 'good' }])
    await choose(host)
    w.failing['message::send'] = 'You are not in this channel.'
    await tap(host, 'send')
    expect(host.toasts.at(-1)?.text).toBe('You are not in this channel.')
    expect(waiting(host)).toEqual(['4 B'])
    await host.itemPress('conversations', 'secret')
    await host.tick(20)
    expect(waiting(host)).toEqual([])
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(waiting(host)).toEqual(['4 B'])
    w.failing = {}
    await tap(host, 'send')
    expect(did('message::send').at(-1)).toMatchObject({ files: ['f-good.txt'] })
  })

  test('that can not be taken are named, and at most ten go', async () => {
    const { calls } = worker()
    const { host } = await general(calls, 1024)
    host.files.next([
      { name: 'large.mov', size: 2048 },
      { name: 'folder', unreadable: true },
      ...Array.from({ length: 8 }, (_, i) => ({ name: `${i}.txt`, bytes: 'x' })),
    ])
    await choose(host)
    await host.tick(50)
    expect(host.toasts.at(-1)?.text).toBe('large.mov: It is larger than 1 KB. 1 more could not be taken.')
    expect(waiting(host)).toHaveLength(8)
    host.files.next(Array.from({ length: 3 }, (_, i) => ({ name: `more-${i}.txt`, bytes: 'x' })))
    await choose(host)
    await host.tick(50)
    expect(host.toasts.at(-1)?.text).toBe('A message has at most 10 files.')
    expect(waiting(host)).toHaveLength(10)
  })
})

// 10 is the messages of the Chat: an app that has those and no files yet.
test.each([9, 10])('an app that can not choose files does not offer it: it draws %i', async (draws) => {
  const w = world()
  const { host } = await open(w, {}, {}, {}, draws)
  await host.itemPress('conversations', 'general')
  await host.tick(20)
  await tap(host, 'attach')
  expect([host.findAll('add-files').length, host.findAll('make').length]).toEqual([0, 1])
})
