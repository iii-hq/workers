import { beforeEach, describe, expect, it, vi } from 'vitest'
import { DOWNLOAD_MAX_BYTES, downloadFile } from './download-file'

const { call, saveBlob } = vi.hoisted(() => ({
  call: vi.fn(),
  saveBlob: vi.fn(),
}))
vi.mock('./iii-client', () => ({ getIiiClient: async () => ({ call }) }))
vi.mock('./save-blob', () => ({ saveBlob }))

const file = Uint8Array.from({ length: 10 }, (_, i) => 250 + i)

/** Answers as the worker does, in pieces of at most four bytes. */
function serve(mtime: (offset: number) => number = () => 1) {
  call.mockImplementation(
    async (_id: string, { offset }: { offset: number }) => {
      const bytes = file.slice(offset, offset + 4)
      return {
        size: file.length,
        length: bytes.length,
        content: btoa(String.fromCharCode(...bytes)),
        mtime: mtime(offset),
      }
    },
  )
}

beforeEach(() => {
  call.mockReset()
  saveBlob.mockReset()
})

describe('downloadFile', () => {
  it('puts the pieces together under the name of the file', async () => {
    serve()
    const onProgress = vi.fn()
    await downloadFile('/work/out/shots.zip', { onProgress })
    expect(call.mock.calls.map(([id, { offset }]) => [id, offset])).toEqual([
      ['shell::workspace::read-bytes', 0],
      ['shell::workspace::read-bytes', 4],
      ['shell::workspace::read-bytes', 8],
    ])
    const [blob, name] = saveBlob.mock.calls[0]
    expect(name).toBe('shots.zip')
    expect(new Uint8Array(await blob.arrayBuffer())).toEqual(file)
    expect(onProgress.mock.calls).toEqual([
      [4, 10],
      [8, 10],
    ])
  })

  it('saves nothing of a file that changed meanwhile', async () => {
    serve((offset) => (offset > 4 ? 2 : 1))
    await expect(downloadFile('/work/a.zip')).rejects.toThrow('changed')
    expect(saveBlob).not.toHaveBeenCalled()
  })

  it('reads no more and saves nothing once it is cancelled', async () => {
    serve()
    const abort = new AbortController()
    await downloadFile('/work/a.zip', {
      signal: abort.signal,
      onProgress: () => abort.abort(),
    })
    expect(call).toHaveBeenCalledTimes(2)
    expect(saveBlob).not.toHaveBeenCalled()
  })

  it('stops after the first piece of a file that is too large', async () => {
    call.mockResolvedValue({
      size: DOWNLOAD_MAX_BYTES + 1,
      length: 1,
      content: btoa('a'),
      mtime: 1,
    })
    await expect(downloadFile('/work/a.iso')).rejects.toThrow('512 MB')
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('finds a file in the home folder of that machine', async () => {
    call.mockImplementation(async (id: string) =>
      id === 'shell::workspace::roots'
        ? { home: '/home/ada' }
        : { size: 1, length: 1, content: btoa('a'), mtime: 1 },
    )
    await downloadFile('~/out/shots.zip')
    expect(call.mock.calls[1][1]).toMatchObject({
      path: '/home/ada/out/shots.zip',
    })
    expect(saveBlob.mock.calls[0][1]).toBe('shots.zip')
    call.mockResolvedValue({ home: null })
    await expect(downloadFile('~/out/shots.zip')).rejects.toThrow('home folder')
  })

  it('says in plain words that the file is gone', async () => {
    call.mockRejectedValue(
      new Error('C211: /work/a.zip: not found or not accessible. Verify …'),
    )
    await expect(downloadFile('/work/a.zip')).rejects.toThrow(
      'This file is not there any more, or iii may not read it.',
    )
  })

  it('saves an empty file', async () => {
    call.mockResolvedValue({ size: 0, length: 0, content: '', mtime: 1 })
    await downloadFile('/work/empty.zip')
    expect(saveBlob.mock.calls[0][0].size).toBe(0)
  })
})
