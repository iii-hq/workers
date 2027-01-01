// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { readBinaryFile } from '../binary-load'
import { PICTURE_BYTES, problemOf, readDocument, readPictures } from '../document/read'
import { bringWorker, onSetupNote, setupNote, workerState } from '../document/worker'

afterEach(() => vi.useRealTimers())

function engine(answer: (id: string, payload: Record<string, unknown>) => unknown) {
  const call = vi.fn(async (id: string, payload: Record<string, unknown>) => answer(id, payload))
  const handlers = new Map<string, (event: unknown) => void>()
  const observed = new Map<string, string>()
  const connection = new Set<(state: unknown) => void>()
  const iii = {
    call,
    browserId: 'tab',
    on: (id: string, handler: (event: unknown) => void) => {
      handlers.set(`${id}::tab`, handler)
      return () => void handlers.delete(`${id}::tab`)
    },
    observe: ({ function_id }: { function_id: string }, target: string) => {
      observed.set(function_id, target)
      return () => void observed.delete(function_id)
    },
    addConnectionStateListener: (listener: (state: unknown) => void) => {
      connection.add(listener)
      return () => void connection.delete(listener)
    },
  }
  return {
    host: { iii } as unknown as Host,
    call,
    emit: (id: string, event: unknown = {}) => handlers.get(observed.get(id) ?? '')?.(event),
    connect: () => {
      for (const listener of connection) listener('connected')
    },
    left: () => handlers.size + observed.size + connection.size,
  }
}
/** Lets every answer that is there arrive; no time goes by. */
const settle = () => vi.advanceTimersByTimeAsync(0)
const file = new Blob(['hello'])

describe('reading a document', () => {
  it('hands over the bytes and the bare name, never a path', async () => {
    const { host, call } = engine(() => ({ body: { text: 'Hi[^3]', truncated: true }, asset_count: 2 }))
    expect(await readDocument(host, file, 'private/plans/a.docx')).toEqual({ body: 'Hi\\[3\\]', notes: '', cut: true, notesMissing: true, assets: 2 })
    expect(call).toHaveBeenCalledWith('document::to-markdown', { bytes_base64: btoa('hello'), file_name: 'a.docx', max_chars: 1_000_000 }, expect.anything())
    expect(JSON.stringify(call.mock.calls)).not.toContain('private')
    expect(call.mock.calls[0][1]).not.toHaveProperty('path')
  })

  it('refuses a file over 32 MB after its first piece, and names the limit', async () => {
    const { host, call } = engine(() => ({ size: 60 * 1024 * 1024, offset: 0, length: 4, content: btoa('PK\x03\x04'), mtime: 1, eof: false }))
    await expect(readBinaryFile(host, '/a.pptx', { kind: 'document', mime: 'x' })).rejects.toThrow(/60\.0 .*only files up to 32\.0/)
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('asks for as many pictures as fit into one message, and counts the rest', async () => {
    const MIB = 1024 * 1024
    const sizes = [5 * MIB, 9 * MIB, 5 * MIB, 5 * MIB, 1]
    const { host, call } = engine((_id, { include_bytes, max_assets }) => ({
      total_count: 30,
      assets: sizes.slice(0, (max_assets as number | undefined) ?? 24).map((size_bytes) => ({
        media_type: 'image/png',
        size_bytes,
        ...(include_bytes === false || size_bytes > 8 * MIB ? {} : { bytes_base64: 'AAAA' }),
      })),
    }))
    const read = await readPictures(host, file, 'a.pptx')
    expect(PICTURE_BYTES).toBeLessThan(12 * MIB)
    // The 9 MiB one is left out by the worker itself, so it takes no room.
    expect(call.mock.calls.map(([, { include_bytes, max_assets }]) => [include_bytes, max_assets])).toEqual([[false, undefined], [undefined, 3]])
    expect(read).toEqual({ sources: ['data:image/png;base64,AAAA', 'data:image/png;base64,AAAA'], total: 30 })
  })

  it('asks for fewer when the worker is set to send large pictures too', async () => {
    const MIB = 1024 * 1024
    const { host, call } = engine((_id, { include_bytes, max_assets }) => {
      if (include_bytes !== false && max_assets !== 1) throw new Error('payload_too_large: the message is over 16777216 bytes')
      return { total_count: 2, assets: [9 * MIB, 9 * MIB].slice(0, (max_assets as number | undefined) ?? 24).map((size_bytes) => ({ media_type: 'image/png', size_bytes, ...(include_bytes === false ? {} : { bytes_base64: 'AAAA' }) })) }
    })
    expect(await readPictures(host, file, 'a.pptx')).toEqual({ sources: ['data:image/png;base64,AAAA'], total: 2 })
    expect(call.mock.calls.map(([, { max_assets }]) => max_assets)).toEqual([undefined, 2, 1])
  })

  it('asks for no bytes when not even the first picture fits', async () => {
    const { host, call } = engine(() => ({ total_count: 0, assets: [] }))
    expect(await readPictures(host, file, 'a.pptx')).toEqual({ sources: [], total: 0 })
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('takes only pictures that an <img> draws, and counts the others', async () => {
    const { host } = engine(() => ({
      total_count: 9,
      assets: [
        { media_type: 'image/png', bytes_base64: 'AAAA', size_bytes: 3 },
        { media_type: 'image/x-emf', bytes_base64: 'AAAA' },
        { media_type: 'image/png', omitted: 'too_large' },
        { media_type: 'image/png', bytes_base64: '"><script>' },
        { media_type: 'text/html', bytes_base64: 'AAAA' },
      ],
    }))
    expect(await readPictures(host, file, 'a.pptx')).toEqual({ sources: ['data:image/png;base64,AAAA'], total: 9 })
  })

  it('knows what the worker says is wrong', () => {
    const cases: [string, string][] = [
      ['markdown conversion failed: x — the document is encrypted; nothing here can open it, so ask for an unlocked copy', 'locked'],
      ['markdown conversion failed: x — the document crossed a fixed safety limit while parsing; it cannot be read here', 'large'],
      ['document is 9 bytes, over the configured max_input_bytes of 7', 'large'],
      ['a.docx: … did not name one either. Pass `format` if you know what it is.', 'unknown'],
      ['markdown conversion failed: x — the file is structurally unusable; it is likely truncated or not the format it claims', 'broken'],
      ['markdown conversion failed: x — a part the format requires is absent; the file is incomplete', 'broken'],
      ['Function document::to-markdown not found', 'missing'],
      ['payload_too_large: Serialized JSON envelope is 9 bytes; target worker accepts up to 7 bytes.', 'large'],
      ['timeout: Invocation timed out after 120000ms', 'silent'],
      ['invocation stopped', 'silent'],
      ['something else', 'failed'],
    ]
    for (const [message, problem] of cases) expect(problemOf(new Error(message)).problem).toBe(problem)
  })
})

describe('the worker in this project', () => {
  const project = (file: string, ...containers: [string, string][]) => ({ file, containers: containers.map(([container, state]) => ({ container, state })) })

  it('is absent, stopped or starting, in the project that has the IDE', () => {
    expect(workerState({ projects: [project('/a', ['ide', 'ready'])] })).toEqual({ is: 'absent', file: '/a' })
    expect(workerState({ projects: [project('/a', ['ide', 'ready'], ['document', 'stopped'])] })).toEqual({ is: 'stopped', file: '/a' })
    expect(workerState({ projects: [project('/b', ['document', 'ready']), project('/a', ['ide', 'ready'])] })).toEqual({ is: 'absent', file: '/a' })
    expect(workerState({ projects: [project('/a', ['ide', 'ready'], ['document', 'starting'])] })?.is).toBe('starting')
  })

  it('is unknown when Compose is silent or the project cannot be told', () => {
    expect(workerState(null)).toBeNull()
    expect(workerState({ projects: [] })).toBeNull()
    // The only project there is, but not the one this IDE runs in.
    expect(workerState({ projects: [project('/a', ['document', 'stopped'])] })).toBeNull()
    expect(workerState({ projects: [project('/a', ['ide', 'ready']), project('/b', ['ide', 'ready'])] })).toBeNull()
  })

  const FILE = '/a/worker-compose.yaml'
  /** An engine whose operation and worker are only there once said so. */
  function setup() {
    vi.useFakeTimers()
    const now = { added: false, there: false, lost: false }
    const fake = engine((id) => {
      if (now.lost) throw new Error('timeout: Invocation timed out after 10000ms')
      if (id === 'compose::operation') return { status: now.added ? 'succeeded' : 'running' }
      if (id === 'document::detect' && !now.there) throw new Error('Function document::detect not found')
      return {}
    })
    const asked = (id: string) => fake.call.mock.calls.filter(([called]) => called === id).length
    return { ...fake, now, asked }
  }

  it('is added, followed to the end and waited for, without asking again and again', async () => {
    const { host, call, emit, left, now, asked } = setup()
    const notes: string[] = []
    const stop = onSetupNote(() => {
      const note = setupNote()
      if (note !== null) notes.push(note)
    })
    const done = bringWorker(host, { is: 'absent', file: FILE })
    // A second document asks for the same thing.
    expect(bringWorker(host, { is: 'absent', file: FILE })).toBe(done)
    await settle()
    expect(call.mock.calls[0]).toEqual(['compose::add', { file: FILE, workers: ['document'], operation_id: expect.any(String) }, expect.anything()])
    const { operation_id } = call.mock.calls[0][1]
    expect(call.mock.calls[1][1]).toEqual({ operation_id })

    await vi.advanceTimersByTimeAsync(60_000)
    emit('compose::on-operation-progress', { operation_id, phase: 'downloading', terminal: false })
    await settle()
    expect(asked('compose::operation')).toBe(1)
    now.added = true
    emit('compose::on-operation-progress', { operation_id, phase: 'complete', terminal: true })
    await settle()
    expect(asked('compose::operation')).toBe(2)

    await vi.advanceTimersByTimeAsync(60_000)
    expect(asked('document::detect')).toBe(1)
    now.there = true
    emit('engine::on-functions-changed')
    await settle()
    await done
    stop()
    expect(asked('document::detect')).toBe(2)
    expect(notes).toEqual(['Adding the document worker…', 'Waiting for it to start…'])
    expect([setupNote(), left()]).toEqual([null, 0])
  })

  it('looks again when the connection is back, and once more when it hears events again', async () => {
    const { host, connect, now, asked, left } = setup()
    const done = bringWorker(host, { is: 'starting' })
    await settle()
    connect()
    await settle()
    expect(asked('document::detect')).toBe(2)
    // It came up before the page was an observer again.
    now.there = true
    await vi.advanceTimersByTimeAsync(3_000)
    await done
    expect([asked('document::detect'), left()]).toEqual([3, 0])
  })

  it('goes on when an answer is lost', async () => {
    const { host, emit, now } = setup()
    now.lost = true
    const done = bringWorker(host, { is: 'starting' })
    await settle()
    Object.assign(now, { lost: false, there: true })
    emit('engine::on-functions-changed')
    await settle()
    await done
  })

  it('gives up after a while, and says where to look', async () => {
    const { host, left } = setup()
    const failed = expect(bringWorker(host, { is: 'starting' })).rejects.toThrow('It did not start. The Workers page has its log.')
    await vi.advanceTimersByTimeAsync(90_000)
    await failed
    expect(left()).toBe(0)
  })

  it('is started, and a failure says why', async () => {
    const { host, call } = engine((id) => (id === 'compose::up' ? { status: 'failed', error: { message: 'port in use' } } : {}))
    await expect(bringWorker(host, { is: 'stopped', file: '/a' })).rejects.toThrow('port in use')
    expect(setupNote()).toBeNull()
    expect(call).toHaveBeenCalledExactlyOnceWith('compose::up', { file: '/a', container: 'document' }, expect.anything())
  })
})
