import { afterEach, expect, it, vi } from 'vitest'
import { forgetHostTimeForTests, noteHostTime } from '@/lib/host-clock'
import { subagentStatusText } from './context-items-rows'

const HOST = 1_800_000_000_000

afterEach(() => {
  vi.useRealTimers()
  forgetHostTimeForTests()
})

it.each([3 * 60_000, 0, -3 * 60_000])(
  'counts a running sub-agent by the host’s clock on a device %i ms off',
  (off) => {
    vi.useFakeTimers()
    vi.setSystemTime(HOST + off)
    noteHostTime(HOST)
    expect(subagentStatusText('running', HOST - 20_000, undefined)).toBe(
      'Running · 20s',
    )
  },
)
