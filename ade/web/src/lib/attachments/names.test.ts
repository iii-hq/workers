import { describe, expect, it } from 'vitest'

import type { Attachment } from '@/types/chat'
import { pictureNames } from './names'

const chip = (
  id: string,
  offset?: number,
  type = 'image/png',
  name = 'image.png',
): Attachment => ({
  id,
  name,
  size: 1,
  type,
  ...(offset === undefined ? {} : { offset }),
})

describe('pictureNames', () => {
  it('counts pictures by where they stand, not by when they were added', () => {
    const names = pictureNames([
      chip('later', 20),
      chip('no place'),
      chip('notes', 1, 'text/plain', 'notes.txt'),
      chip('drawing', 2, 'image/svg+xml', 'drawing.svg'),
      chip('first', 5),
      chip('no place either'),
      chip('first', 30),
    ])
    expect([...names]).toEqual([
      ['first', 'Image #1'],
      ['later', 'Image #2'],
      ['no place', 'Image #3'],
      ['no place either', 'Image #4'],
    ])
  })
})
