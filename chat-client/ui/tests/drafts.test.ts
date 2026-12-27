import { beforeEach, describe, expect, it, vi } from 'vitest'

const files: { finish: (file: unknown) => void; fail: (error: Error) => void; stop: AbortSignal }[] = []
vi.mock('../src/transfer', () => ({
  isPicture: () => false,
  upload: (_model: unknown, _conversation: string, _file: File, _progress: unknown, stop: AbortSignal) =>
    new Promise((finish, fail) => files.push({ finish, fail, stop })),
}))

const settle = () => new Promise((done) => setTimeout(done))
const info = (id: string) => ({ id, name: `${id}.pdf`, mime: 'application/pdf', size: 3 })
const model = { send: vi.fn(), stoppedTyping: vi.fn() }

async function load() {
  vi.resetModules()
  const drafts = await import('../src/drafts')
  return {
    ...drafts,
    add: (name: string) => drafts.addFile(model as never, 'c', 'c', undefined, new File(['abc'], name), null),
  }
}

beforeEach(() => {
  files.length = 0
  model.send.mockClear()
  const store = new Map<string, string>()
  vi.stubGlobal('sessionStorage', {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => store.set(k, v),
    removeItem: (k: string) => store.delete(k),
  })
  vi.stubGlobal('window', { addEventListener() {}, removeEventListener() {} })
})

describe('a draft', () => {
  it('goes by itself once the files it was sent with are there', async () => {
    const { add, getDraft, sendDraft, setDraft } = await load()
    setDraft('c', (d) => ({ ...d, text: ' the report ' }))
    add('a.pdf')
    expect(sendDraft(model as never, 'c', 'c', undefined)).toBe(true)
    expect(model.send).not.toHaveBeenCalled()
    files[0].finish(info('a'))
    await settle()
    expect(model.send).toHaveBeenCalledWith({ conversation: 'c', thread: null, text: 'the report', files: [info('a')] })
    expect(getDraft('c')).toMatchObject({ text: '', files: [], sending: false })
  })

  it('waits for the person when a file did not make it', async () => {
    const { add, getDraft, sendDraft } = await load()
    add('a.pdf')
    add('b.pdf')
    sendDraft(model as never, 'c', 'c', undefined)
    files[0].finish(info('a'))
    files[1].fail(new Error('gone'))
    await settle()
    expect(model.send).not.toHaveBeenCalled()
    expect(getDraft('c')).toMatchObject({ sending: false, files: [{ error: null }, { error: 'Gone' }] })
  })

  it('stops the upload of a file that is taken out', async () => {
    const { add, getDraft, setDraft } = await load()
    add('a.pdf')
    setDraft('c', (d) => ({ ...d, files: [] }))
    expect(files[0].stop.aborted).toBe(true)
    files[0].finish(info('a'))
    await settle()
    expect(getDraft('c').files).toEqual([])
  })

  it('comes back after a reload, and says which file has to be attached again', async () => {
    const before = await load()
    before.setDraft('c', (d) => ({ ...d, text: 'half a thought' }))
    before.add('a.pdf')
    before.add('b.pdf')
    files[0].finish(info('a'))
    await settle()
    const { getDraft, sendDraft } = await load()
    expect(getDraft('c')).toMatchObject({
      text: 'half a thought',
      files: [
        { name: 'a.pdf', error: null, added: info('a') },
        { name: 'b.pdf', added: null },
      ],
    })
    expect(getDraft('c').files[1].error).toMatch(/Attach it again/)
    expect(sendDraft(model as never, 'c', 'c', undefined)).toBe(false)
  })
})
