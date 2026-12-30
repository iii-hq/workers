import { describe, expect, it } from 'vitest'
import type { Attachment } from '@/types/chat'
import { copyOf, withoutStored } from './copies'

const chip = (more: Partial<Attachment> = {}): Attachment => ({
  id: 'c1',
  name: 'a.txt',
  size: 1,
  type: 'text/plain',
  ...more,
})

describe('copies of a file', () => {
  it('are told by where they are from, never by their name', () => {
    const held = [chip(), chip({ id: 'c2', source: 'ide:/w/a.txt' })]
    expect(copyOf('ide:/w/a.txt', held)?.id).toBe('c2')
    expect(copyOf('ide:/v/a.txt', held)).toBeUndefined()
    expect(copyOf(undefined, held)).toBeUndefined()
  })

  it('lose their stored file with their place, when they can be stored again', () => {
    const file = new File(['x'], 'a.txt')
    expect(withoutStored(chip({ file, attachmentId: 'a1' }))).toEqual(
      chip({ file }),
    )
    const kept = chip({ attachmentId: 'a1' })
    expect(withoutStored(kept)).toBe(kept)
  })
})
