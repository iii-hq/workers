import { describe, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import { putWithFiles, readWithFiles } from './outbox-files'

const file = new File(['%PDF-1.4'], 'map.pdf', {
  type: 'application/pdf',
  lastModified: 7,
})
const map: Attachment = {
  id: 'a',
  // Beside another `map.pdf`.
  name: 'map-2.pdf',
  size: 8,
  type: 'application/pdf',
  file,
}
const stored: Attachment = { id: 'b', name: 'old.png', size: 1, type: 'x' }
const message = { id: 'm', attachments: [map, stored] }

describe('files in the outbox', () => {
  it('stay files where the browser takes them', async () => {
    const put = vi.fn(async () => {})
    await putWithFiles(message, put)
    expect(put.mock.calls).toEqual([[message]])
    expect(readWithFiles(message).attachments[0].file).toBe(file)
  })

  // Prevents: a message that comes back without its file, in a private window of Safari.
  it('are kept as bytes where it refuses files', async () => {
    let kept = message
    await putWithFiles(message, async (value) => {
      if (value.attachments.some((a) => a.file instanceof Blob))
        throw new DOMException('refused', 'DataCloneError')
      kept = structuredClone(value)
    })
    const [back, other] = readWithFiles(kept).attachments
    expect(back.file).toBeInstanceOf(File)
    expect(back.file).toMatchObject({
      name: 'map.pdf',
      type: 'application/pdf',
      lastModified: 7,
    })
    expect(await back.file?.text()).toBe('%PDF-1.4')
    expect(other).toEqual(stored)
  })

  it('say so when nothing can be written at all', async () => {
    const put = vi.fn(async () => {
      throw new Error('full')
    })
    await expect(putWithFiles(message, put)).rejects.toThrow('full')
    const words = { id: 'w', attachments: [stored] }
    put.mockClear()
    await expect(putWithFiles(words, put)).rejects.toThrow('full')
    expect(put).toHaveBeenCalledTimes(1)
  })
})
