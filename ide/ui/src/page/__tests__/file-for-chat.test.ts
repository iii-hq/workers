import type { Host } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui/format', () => ({
  formatBytes: (n: number) => `${n / 1024 / 1024} MB`,
  errorMessage: (error: Error) => error.message,
}))

vi.mock('@iii-dev/console-ui', () => ({}))

import { addFileToChat, attachToChat, fileForChat } from '../file-for-chat'

const text = { savedContent: 'saved', draft: 'typed', readOnly: null, mode: null, size: 5 }
const bytes = { savedContent: '', draft: '', readOnly: 'binary' as const, mode: null, size: 3 }

function host(content = 'abc') {
  const call = vi.fn(async (_id: string, _payload: unknown) => ({
    results: [{ success: true }],
    size: content.length,
    offset: 0,
    length: content.length,
    content: btoa(content),
    mtime: 1,
    eof: true,
  }))
  return { call, host: { iii: { call } } as unknown as Host }
}
const at = (relPath: string) => ({ absPath: `/w/${relPath}`, relPath })

describe('fileForChat', () => {
  it('takes the text as it stands in the editor, under its path in the project', async () => {
    const { call, host: h } = host()
    const file = await fileForChat(h, { ...at('a/config.json'), entry: text, draft: 'typed' })
    expect([file.name, await file.text()]).toEqual(['a/config.json', 'typed'])
    // Only asked whether it may still be read.
    expect(call.mock.calls).toEqual([['coder::read-file', { paths: [{ path: '/w/a/config.json', stat: true }] }]])
  })

  it('keeps back the text of a file the worker no longer reads: protected since, or gone', async () => {
    const h = { iii: { call: vi.fn(async () => ({ results: [{ success: false }] })) } } as unknown as Host
    const open = (missing: boolean) => fileForChat(h, { ...at('a.env'), entry: text, draft: 'typed', missing })
    await expect(open(false)).rejects.toThrow('not accessible')
    await expect(open(true)).rejects.toThrow('can no longer read it')
  })

  it.each([
    ['shots/a.png', 'image/png'],
    ['report.PDF', 'application/pdf'],
    ['data.bin', ''],
  ])('reads %s from the disk, with the reader the tab uses', async (path, type) => {
    const { call, host: h } = host()
    const file = await fileForChat(h, { ...at(path), entry: bytes, draft: '' })
    expect([file.name, file.type, await file.text()]).toEqual([path, type, 'abc'])
    expect(call.mock.calls.map(([id]) => id)).toEqual(['shell::workspace::read-bytes'])
  })

  it('reads the whole of a file the editor shows in part', async () => {
    const { host: h } = host('all of it')
    const entry = { ...text, readOnly: 'truncated' as const }
    expect(await (await fileForChat(h, { ...at('big.log'), entry, draft: 'the start' })).text()).toBe('all of it')
  })

  it('goes by the size on the disk, not by the one the editor remembers', async () => {
    const chunk = { offset: 0, length: 3, content: btoa('abc'), mtime: 1, eof: false }
    const call = vi.fn(async () => ({ ...chunk, size: 40 * 1024 * 1024 }))
    const large = { iii: { call } } as unknown as Host
    await expect(fileForChat(large, { ...at('a.png'), entry: bytes, draft: '' })).rejects.toThrow('limit of 32 MB')
    expect(call).toHaveBeenCalledTimes(1)
    const shrunk = { ...bytes, size: 60 * 1024 * 1024 }
    expect((await fileForChat(host().host, { ...at('a.zip'), entry: shrunk, draft: '' })).size).toBe(3)
  })

  it('attaches nothing the worker refuses to read', async () => {
    const h = { iii: { call: vi.fn().mockRejectedValue(new Error('C211')) } } as unknown as Host
    await expect(fileForChat(h, { ...at('a.png'), entry: bytes, draft: '' })).rejects.toThrow('C211')
  })
})

describe('addFileToChat', () => {
  function page(read: () => Promise<unknown>) {
    const compose = vi.fn((_draft: { files: File[] }) => 'composed')
    return { compose, host: { iii: { call: read }, chat: { compose } } as unknown as Host }
  }
  const answer = { results: [{ success: true }], size: 3, offset: 0, length: 3, content: btoa('abc'), mtime: 1, eof: true }
  const picture = { ...at('a.png'), entry: bytes, draft: '', unsaved: false }

  it.each([
    ['another chat', 's2'],
    ['a closed page', undefined],
  ])('adds nothing when the read ends in %s', async (_what, later) => {
    let arrive: (chunk: unknown) => void = () => {}
    const { compose, host: h } = page(() => new Promise((resolve) => (arrive = resolve)))
    let chat: string | undefined = 's1'
    const note = addFileToChat(h, picture, () => chat)
    chat = later
    arrive(answer)
    expect(await note).toBe('a.png was not added: the chat changed while the file was read.')
    expect(compose).not.toHaveBeenCalled()
  })

  it('says which version went in', async () => {
    const { compose, host: h } = page(async () => answer)
    const typed = { ...at('a.md'), entry: text, draft: 'typed' }
    const add = (file: Parameters<typeof addFileToChat>[1]) => addFileToChat(h, file, () => 's1')
    expect(await add(picture)).toBe('Added a.png to the message, as it is on the disk now.')
    expect(await add({ ...typed, unsaved: false })).toBe('Added a.md to the message.')
    expect(await add({ ...typed, unsaved: true })).toContain('with what is not saved')
    expect(await add({ ...typed, name: '/w/a.md', unsaved: false })).toContain('Added a.md')
    expect(compose.mock.calls.map(([{ files }]) => files[0].name)).toEqual(['a.png', 'a.md', 'a.md', '/w/a.md'])
  })

  it('does not say "Added" where no chat can take it', async () => {
    const { compose, host: h } = page(async () => answer)
    compose.mockReturnValue('unavailable')
    expect(await addFileToChat(h, picture, () => null)).toBe(
      'a.png was not added: there is no chat here. Open the IDE beside a chat and try again.',
    )
  })

  it('says why a file was not added', async () => {
    const { compose, host: h } = page(async () => {
      throw new Error('It is gone.')
    })
    expect(await addFileToChat(h, picture, () => 's1')).toBe('a.png was not added. It is gone.')
    expect(compose).not.toHaveBeenCalled()
  })
})

describe('attachToChat', () => {
  const file = new File(['x'], 'a.txt')
  const chat = (...results: (string | undefined)[]) => {
    const compose = vi.fn()
    for (const result of results) compose.mockReturnValueOnce(result)
    return { compose, host: { chat: { compose } } as unknown as Host }
  }

  it('hands over the file alone and where it is from, and never sends', () => {
    const { compose, host: h } = chat('composed')
    expect(attachToChat(h, file, '/w/a.txt', null)).toBe('composed')
    const [draft] = compose.mock.calls[0]
    expect(draft).toEqual({
      files: [file],
      sources: ['/w/a.txt'],
      beside: 'ext:ide',
      ifUnambiguous: true,
    })
  })

  it('goes to the chat of the page, else to the only one that is open', () => {
    const own = chat('composed')
    expect(attachToChat(own.host, file, '/w/a.txt', 's1')).toBe('composed')
    const only = { files: [file], sources: ['/w/a.txt'], beside: 'ext:ide', ifUnambiguous: true }
    expect(own.compose.mock.calls).toEqual([[{ ...only, sessionId: 's1' }]])
    // One that doesn't know the chat's id: never a guess between several.
    const several = chat('ambiguous')
    expect(attachToChat(several.host, file, '/w/a.txt', 's1')).toBe('ambiguous')
    expect(several.compose).toHaveBeenCalledTimes(1)
    // An older console says nothing, and has taken it: never twice.
    const old = chat(undefined)
    expect(attachToChat(old.host, file, '/w/a.txt', 's1')).toBe('composed')
    expect(old.compose).toHaveBeenCalledTimes(1)
    expect(attachToChat(chat('unavailable', 'composed').host, file, '/w/a.txt', 's1')).toBe('composed')
    expect(attachToChat(chat('unavailable', 'ambiguous').host, file, '/w/a.txt', 's1')).toBe('ambiguous')
    expect(attachToChat(chat('ambiguous').host, file, '/w/a.txt', null)).toBe('ambiguous')
  })
})
