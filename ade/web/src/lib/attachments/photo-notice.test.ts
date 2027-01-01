import { describe, expect, it } from 'vitest'

import type { Attachment } from '@/types/chat'
import { photoNotice } from './photo-notice'

function attachment(name: string, start: string, type = ''): Attachment {
  const file = new File(
    [Uint8Array.from(start, (char) => char.charCodeAt(0))],
    name,
    { type },
  )
  return { id: name, name, size: file.size, type, file }
}

const heic = (name: string) => attachment(name, '\0\0\0\x18ftypheic')
const cannot = async () => false
const can = async () => true

describe('photoNotice', () => {
  it('names a HEIC photo without a type that the browser cannot convert', async () => {
    expect(await photoNotice([heic('IMG_1.HEIC')], cannot)).toContain(
      "won't see IMG_1.HEIC",
    )
    expect(
      await photoNotice([heic('IMG_1.HEIC'), heic('IMG_2.jpg')], cannot),
    ).toContain('IMG_1.HEIC, IMG_2.jpg')
  })

  it('says nothing where the browser converts it', async () => {
    expect(await photoNotice([heic('IMG_1.HEIC')], can)).toBeNull()
  })

  it('says nothing about other files, or a chip without its bytes', async () => {
    const { file: _, ...chip } = heic('old.heic')
    const others = [
      attachment('shot.png', '\x89PNG\r\n\x1a\n', 'image/png'),
      attachment('notes.heic', 'only text'),
      chip,
    ]
    expect(await photoNotice(others, cannot)).toBeNull()
  })
})
