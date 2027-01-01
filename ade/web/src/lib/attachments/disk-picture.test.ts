import { describe, expect, it, vi } from 'vitest'
import {
  type DiskPicture,
  loadDiskPicture,
  PictureChangedError,
  pictureRead,
} from './disk-picture'

const call = {
  functionId: 'claude-code::Read',
  input: { file_path: '/tmp/shots/flow.JPG' },
  output: { content: [{ type: 'text', text: '[image]' }], details: undefined },
  createdAt: 5_000,
}

describe('pictureRead', () => {
  it('names the file of a read that answered with a picture', () => {
    expect(pictureRead(call)).toEqual({
      path: '/tmp/shots/flow.JPG',
      mime: 'image/jpeg',
      readBy: 5_000,
    })
    // A picture made by a call of the same step is there by the answer.
    expect(pictureRead({ ...call, settledAt: 9_000 })?.readBy).toBe(9_000)
  })

  it('leaves every other call alone', () => {
    const text = (value: string) => ({
      content: [{ type: 'text', text: value }],
    })
    for (const other of [
      { functionId: 'claude-code::Bash' },
      { input: { file_path: '/tmp/notes.md' } },
      { input: { file_path: 'flow.jpg' } },
      { input: undefined },
      { output: text('a picture of [image]') },
      { output: undefined },
      { output: { error: { message: 'no such file' } } },
    ]) {
      expect(pictureRead({ ...call, ...other })).toBeUndefined()
    }
  })
})

describe('loadDiskPicture', () => {
  const file = (bytes: Uint8Array, mtime: number) =>
    vi.fn(async (_id: string, payload: Record<string, unknown>) => {
      const offset = payload.offset as number
      const part = bytes.slice(offset, offset + (payload.length as number))
      return {
        content: Buffer.from(part).toString('base64'),
        size: bytes.length,
        length: part.length,
        mtime,
      }
    })
  const picture = (path: string): DiskPicture => ({
    path,
    mime: 'image/png',
    readBy: 5_000,
  })

  it('reads a large file in parts that join, once', async () => {
    const bytes = new Uint8Array(2_500_000).map((_, i) => i % 251)
    const read = file(bytes, 4)
    const [url, again] = await Promise.all([
      loadDiskPicture(picture('/large.png'), read),
      loadDiskPicture(picture('/large.png'), read),
    ])
    expect(again).toBe(url)
    expect(read).toHaveBeenCalledTimes(3)
    const encoded = url.slice('data:image/png;base64,'.length)
    expect(Buffer.from(encoded, 'base64').equals(Buffer.from(bytes))).toBe(true)
  })

  it('never shows a file written after the agent read it', async () => {
    await expect(
      loadDiskPicture(picture('/new.png'), file(new Uint8Array(3), 6)),
    ).rejects.toBeInstanceOf(PictureChangedError)
  })

  it('tries again after a failure', async () => {
    await expect(
      loadDiskPicture(picture('/again.png'), async () => {
        throw new Error('offline')
      }),
    ).rejects.toThrow('offline')
    await expect(
      loadDiskPicture(picture('/again.png'), file(new Uint8Array(3), 4)),
    ).resolves.toBe('data:image/png;base64,AAAA')
  })
})
