// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  dismissTitleNotice,
  regenerateTitle,
  useTitleNotice,
  useTitleWriting,
} from './title-regeneration'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const call = vi.fn()
let root: Root
let writing: boolean
let notice: string | undefined

function Probe({ since }: { since?: number }) {
  writing = useTitleWriting({
    id: 'c1',
    sessionMetadata: { title_writing_at_ms: since },
  })
  notice = useTitleNotice()?.text
  return null
}

const show = (since?: number) =>
  act(async () => root.render(<Probe since={since} />))

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  call.mockReset()
  root = createRoot(document.createElement('div'))
  dismissTitleNotice()
  await show()
})

afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('regenerateTitle', () => {
  it('asks once at a time, and a new title needs no words', async () => {
    let answer: (value: unknown) => void = () => {}
    call.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    await act(async () => {
      void regenerateTitle('c1')
      void regenerateTitle('c1')
    })
    expect(call).toHaveBeenCalledTimes(1)
    expect(call.mock.calls[0].slice(0, 2)).toEqual([
      'harness::regenerate-title',
      { session_id: 'c1' },
    ])
    expect(writing).toBe(true)
    await act(async () => answer({ status: 'renamed' }))
    expect(writing).toBe(false)
    expect(notice).toBeUndefined()
  })

  it.each([
    ['unchanged', 'Title kept. The current title already fits this chat.'],
    ['superseded', undefined],
  ])('says what happened: %s', async (status, text) => {
    call.mockResolvedValue({ status })
    await act(async () => regenerateTitle('c1'))
    expect(notice).toBe(text)
  })

  it("shows the harness's own sentence when it fails", async () => {
    call.mockRejectedValue({
      code: 'invocation_failed',
      message:
        'handler error: {"code":"no_title","message":"No model can write a title right now.","session_id":"c1"}',
    })
    await act(async () => regenerateTitle('c1'))
    expect(notice).toBe(
      'Failed to regenerate the title. No model can write a title right now.',
    )
    expect(writing).toBe(false)
  })
})

describe('useTitleWriting', () => {
  it('follows the mark on the chat, but not a stale one', async () => {
    await show(Date.now())
    expect(writing).toBe(true)
    await act(async () => vi.advanceTimersByTime(121_000))
    expect(writing).toBe(false)
    await show(Date.now())
    expect(writing).toBe(true)
    await show()
    expect(writing).toBe(false)
  })
})
