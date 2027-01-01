// @vitest-environment jsdom
import type { Drawing } from '@iii-workers/draw'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import { canDrawOn, drawnAttachment, namedAs, originalOf } from './drawings'

const { paint } = vi.hoisted(() => ({ paint: vi.fn() }))
vi.mock('@iii-workers/draw', () => ({ paint }))

const drawing = (id: string): Drawing => ({
  version: 1,
  width: 4,
  height: 4,
  marks: [
    { id, kind: 'text', x: 1, y: 1, text: 'here', size: 12, color: 'rose' },
  ],
})
const file = new File(['webp'], 'shot.webp', { type: 'image/webp' })
const chip = { id: 'c', name: 'shot-2.webp', size: 4, type: 'image/webp', file }

beforeEach(() => {
  paint
    .mockReset()
    .mockResolvedValue(new Blob(['jpeg'], { type: 'image/jpeg' }))
})

describe('namedAs', () => {
  it.each([
    ['shot.webp', 'image/jpeg', 'shot.jpg'],
    ['moving.gif', 'image/png', 'moving.png'],
    ['photo.JPEG', 'image/jpeg', 'photo.JPEG'],
    ['v1.2.png', 'image/png', 'v1.2.png'],
    ['clipboard', 'image/png', 'clipboard.png'],
    ['.hidden', 'image/png', '.hidden.png'],
  ])('%s as %s is %s', (name, type, named) => {
    expect(namedAs(name, type)).toBe(named)
  })
})

describe('drawnAttachment', () => {
  it('is a file of its own, called as the chip was, of the type it has now', async () => {
    const painted = await drawnAttachment(originalOf(chip), drawing('a'))
    expect(paint).toHaveBeenCalledWith(file, drawing('a'), { notes: false })
    expect(painted).toMatchObject({ name: 'shot-2.jpg', type: 'image/jpeg' })
    expect(await painted.file?.text()).toBe('jpeg')
    expect(painted.id).not.toBe('c')
    expect(painted).not.toHaveProperty('attachmentId')
  })

  // Prevents: marks painted twice, or a second JPEG made from the first.
  it('is always painted on the original, with the marks it has', async () => {
    const first = await drawnAttachment(originalOf(chip), drawing('a'))
    const again = originalOf(first as Attachment & { file: File })
    expect(again).toEqual({
      original: file,
      name: 'shot-2.webp',
      drawing: drawing('a'),
    })
    await drawnAttachment(again, drawing('b'))
    expect(paint).toHaveBeenLastCalledWith(file, drawing('b'), { notes: false })
  })

  it('is the original again without marks', async () => {
    const first = await drawnAttachment(originalOf(chip), drawing('a'))
    paint.mockClear()
    const back = await drawnAttachment(
      originalOf(first as Attachment & { file: File }),
      null,
    )
    expect(back).toMatchObject({ name: 'shot-2.webp', file })
    expect(paint).not.toHaveBeenCalled()
  })
})

it('only a picture whose bytes are here can be drawn on', () => {
  expect(canDrawOn(chip)).toBe(true)
  expect(canDrawOn({ ...chip, file: undefined })).toBe(false)
  expect(canDrawOn({ ...chip, type: 'application/pdf' })).toBe(false)
})
