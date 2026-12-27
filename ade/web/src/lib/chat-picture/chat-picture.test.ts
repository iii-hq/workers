// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { readAppearance, writeAppearance } from '../appearance-prefs'
import { startChatPicture } from './chat-picture'
import { type ChatPicture, loadPicture } from './picture-file'

vi.mock('./picture-file', () => ({ loadPicture: vi.fn() }))
const load = vi.mocked(loadPicture)

let stop = () => {}
beforeEach(() => {
  localStorage.clear()
  load.mockReset()
})
afterEach(() => {
  stop()
  writeAppearance({ chatPicture: null })
})

it('lets go of a picture the browser no longer has', async () => {
  load.mockResolvedValue(null)
  writeAppearance({ chatPicture: 'gone' })
  stop = startChatPicture()
  await vi.waitFor(() => expect(readAppearance().chatPicture).toBeNull())
})

it('keeps the choice when the picture could not be read, and tries again', async () => {
  load.mockRejectedValueOnce(new Error('busy')).mockResolvedValue(null)
  writeAppearance({ chatPicture: 'there' })
  stop = startChatPicture()
  await vi.waitFor(() => expect(load).toHaveBeenCalledTimes(1))
  await new Promise((done) => setTimeout(done))
  expect(readAppearance().chatPicture).toBe('there')
  writeAppearance({ chatPictureStrength: 50 })
  await vi.waitFor(() => expect(load).toHaveBeenCalledTimes(2))
})

it('leaves a newer choice alone when the one before is gone', async () => {
  let answer: (picture: ChatPicture | null) => void = () => {}
  load
    .mockReturnValueOnce(new Promise((done) => (answer = done)))
    .mockRejectedValue(new Error('busy'))
  writeAppearance({ chatPicture: 'old' })
  stop = startChatPicture()
  writeAppearance({ chatPicture: 'new' })
  answer(null)
  await new Promise((done) => setTimeout(done))
  expect(readAppearance().chatPicture).toBe('new')
})
