import { describe, expect, it } from 'vitest'
import { attachmentsFromFiles } from './from-files'
import { audioType, isRecording } from './recording'

describe('audioType', () => {
  it('gives a recording without a type the one of its name', () => {
    expect(audioType({ name: 'memo.M4A', type: '' })).toBe('audio/mp4')
    expect(audioType({ name: 'note.ogg', type: 'video/ogg' })).toBe('audio/ogg')
    expect(audioType({ name: 'memo.m4a', type: 'audio/x-m4a' })).toBe(
      'audio/x-m4a',
    )
  })

  it('leaves every other file as it is', () => {
    expect(audioType({ name: 'notes', type: '' })).toBe('')
    expect(audioType({ name: 'film.ogv', type: 'video/ogg' })).toBe('video/ogg')
    expect(audioType({ name: 'song.mp3', type: 'text/plain' })).toBe(
      'text/plain',
    )
  })
})

describe('isRecording', () => {
  it('goes by the type, and by the name when that says little', () => {
    expect(isRecording({ name: 'memo', type: 'audio/webm' })).toBe(true)
    expect(isRecording({ name: 'note.OGG', type: 'application/ogg' })).toBe(
      true,
    )
    expect(isRecording({ name: 'film.webm', type: 'video/webm' })).toBe(false)
    expect(isRecording({ name: 'song.mp3', type: 'text/plain' })).toBe(false)
  })
})

it('keeps the type of a picked recording for the store', async () => {
  const [memo, other] = await attachmentsFromFiles([
    new File(['sound'], 'memo.m4a'),
    new File(['?'], 'unknown'),
  ])
  expect(memo.type).toBe('audio/mp4')
  expect(other.type).toBe('application/octet-stream')
})
