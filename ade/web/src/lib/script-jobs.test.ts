import { afterEach, expect, it, vi } from 'vitest'
import cases from './script-job-ids.golden.json'
import { jobIdFor, parseJobId } from './script-jobs'

afterEach(() => vi.restoreAllMocks())

it.each(cases.built)(
  'builds and reads $id',
  ({ id, chat, script, name, run }) => {
    vi.spyOn(crypto, 'randomUUID').mockReturnValue(
      run as ReturnType<typeof crypto.randomUUID>,
    )
    expect(jobIdFor(chat, { id: script, name })).toBe(id)
    expect(parseJobId(id)).toEqual({
      jobId: id,
      chatId: chat,
      scriptId: script,
      name,
    })
  },
)

it.each(cases.read)('reads the chat of $id', ({ id, chat }) => {
  expect(parseJobId(id)?.chatId).toBe(chat)
})

it.each(cases.refused)('finds no chat in "%s"', (id) => {
  expect(parseJobId(id)).toBeNull()
})
