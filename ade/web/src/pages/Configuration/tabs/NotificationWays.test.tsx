// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { timeZone } from '@/lib/notices/phone'
import {
  GENERAL_ANCHOR as A,
  generalSearchFields,
} from '../lib/general-settings-index'
import {
  buildSettingsSearchIndex,
  searchSettings,
} from '../lib/settings-search'
import { NotificationsSection } from './NotificationsSection'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  handlers: new Map<string, (event: unknown) => void>(),
  observed: new Map<string, (event: unknown) => void>(),
  connection: (_state: string): void => {},
}))
vi.mock('@/lib/backend', () => ({ getDefaultBackend: () => ({ id: 'real' }) }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: mocks.call,
    on: (id: string, handler: (event: unknown) => void) => {
      mocks.handlers.set(`${id}::tab`, handler)
      return () => mocks.handlers.delete(`${id}::tab`)
    },
    observe: ({ function_id }: { function_id: string }, target: string) => {
      const handler = mocks.handlers.get(target)
      if (handler) mocks.observed.set(function_id, handler)
      return () => mocks.observed.delete(function_id)
    },
    addConnectionStateListener: (listener: (state: string) => void) => {
      mocks.connection = listener
      return () => {}
    },
  }),
}))

const way = {
  name: 'Phone',
  worker: 'ntfy',
  namespace: 'local',
  function_id: 'ntfy::tell',
}
const other = { ...way, name: 'Tablet', function_id: 'ntfy::tablet' }
const offered = [way, other]
const on = { ...way, since_ms: 42, titles: false }
const hours = { from: '22:00', to: '07:00', time_zone: timeZone() }
const exception = 'Questions and approvals still get through'
const error = 'This was not saved. Try again in a moment.'
let root: Root
let host: HTMLElement
const mount = async () => {
  await act(async () => root.render(<NotificationsSection />))
}
const toggle = (name: string) =>
  host.querySelector<HTMLElement>(`[role="switch"][aria-label="${name}"]`)
const checked = (name: string) => toggle(name)?.getAttribute('aria-checked')
const change = (name: string) => act(async () => toggle(name)?.click())
const test = () =>
  [...host.querySelectorAll('button')].find(
    (b) => b.textContent === 'Send a test',
  )
const emit = (event: unknown) =>
  mocks.observed.get('notifications::on-ways-changed')?.(event)
const status = () => host.querySelector('[role="status"]')?.textContent
const alert = () => host.querySelector('[role="alert"]')?.textContent

beforeEach(() => {
  mocks.call.mockReset().mockResolvedValue({ offered })
  setChatCapabilitiesForTests({ notificationWays: true })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  vi.useRealTimers()
  expect(mocks.observed.size).toBe(0)
  expect(mocks.handlers.size).toBe(0)
})

describe('Away from the ADE', () => {
  it('has no rows, reads or observers without the list function', async () => {
    setChatCapabilitiesForTests({ notifications: true })
    await mount()
    expect(host.textContent).not.toContain('Away from the ADE')
    expect(mocks.call).not.toHaveBeenCalled()
    expect(mocks.observed.size).toBe(0)
    await act(async () =>
      setChatCapabilitiesForTests({ notificationWays: true }),
    )
    expect(checked('Phone')).toBe('false')
    expect(host.textContent).not.toContain('nothing arrives')
    expect(host.textContent).not.toContain('Sounds only.')
  })

  it('indexes the controls only when available', () => {
    const fields = (notificationWays: boolean) =>
      buildSettingsSearchIndex([
        {
          id: 'general',
          name: 'General',
          aliases: [],
          description: '',
          fields: generalSearchFields(false, { notificationWays }),
        },
      ])
    for (const [query, anchor] of [
      ['push', A.notificationWays],
      ['send a test', A.wayTest],
      ['titles', A.wayTitles],
      ['quiet hours', A.wayQuiet],
      ['approvals', A.wayNeedsYou],
    ]) {
      const matches = (enabled: boolean) =>
        searchSettings(fields(enabled), query).flatMap((hit) =>
          hit.fields.map(({ field }) => field.anchor),
        )
      expect(matches(true)).toContain(anchor)
      expect(matches(false)).not.toContain(anchor)
    }
  })

  it('says when nothing is offered and picks up a new worker', async () => {
    vi.useFakeTimers()
    mocks.call.mockResolvedValueOnce({ offered: [] })
    await mount()
    expect(host.textContent).toContain('No worker here can reach your phone.')
    expect(toggle('Quiet hours')).toBeNull()
    await act(async () => {
      mocks.observed.get('engine::on-functions-changed')?.({})
      await vi.advanceTimersByTimeAsync(350)
    })
    expect(checked('Phone')).toBe('false')
  })

  it('renders worker words as plain text and names the function and worker', async () => {
    mocks.call.mockResolvedValue({
      offered: [{ ...way, name: '<em>work</em>' }, other],
    })
    await mount()
    expect(host.textContent).toContain('<em>work</em>')
    expect(host.querySelector('em')).toBeNull()
    expect(host.textContent).toContain('from the worker ntfy · ntfy::tell')
    expect(host.textContent).not.toMatch(/recommended/i)
    expect(checked('Tablet')).toBe('false')
    expect(test()).toBeUndefined()
    expect(toggle('Show titles there')).toBeNull()
  })

  it.each([
    ['sent', 'It should have rung just now'],
    [
      'refused',
      'It did not take the message. Nothing else goes there before it does.',
    ],
    ['unknown', 'Nobody can say whether it arrived.'],
  ])(
    'keeps the first answer (%s) when the switch event comes first',
    async (sent, message) => {
      await mount()
      mocks.call
        .mockImplementationOnce(async () => {
          emit({ now: on })
          return { offered, on, sent }
        })
        .mockResolvedValue({ offered, on })
      await change('Phone')
      expect(mocks.call).toHaveBeenCalledWith('notifications::ways::set', {
        on: true,
        function_id: way.function_id,
        worker: way.worker,
      })
      expect(checked('Phone')).toBe('true')
      expect(checked('Show titles there')).toBe('false')
      expect(status()).toBe(message)
      expect(host.textContent).toContain(
        "An agent may have written them. They lie on that service's server, and a locked phone may show them.",
      )
    },
  )

  it('asks nothing about titles where the way has words of its own', async () => {
    const fixed = { ...way, fixed_words: true }
    mocks.call.mockResolvedValue({ offered: [fixed], on: { ...on, ...fixed } })
    await mount()
    expect(checked('Phone')).toBe('true')
    expect(toggle('Show titles there')).toBeNull()
    expect(test()).toBeDefined()
  })

  it('tests, lets titles through separately, and keeps only one way on', async () => {
    mocks.call.mockResolvedValue({ offered, on })
    await mount()
    mocks.call.mockResolvedValueOnce({ offered, on, sent: 'unknown' })
    await act(async () => test()?.click())
    expect(mocks.call).toHaveBeenLastCalledWith('notifications::ways::test', {})
    expect(status()).toBe('Nobody can say whether it arrived.')
    mocks.call.mockResolvedValueOnce({ offered, on: { ...on, titles: true } })
    await change('Show titles there')
    expect(mocks.call).toHaveBeenLastCalledWith('notifications::ways::set', {
      on: true,
      function_id: way.function_id,
      worker: way.worker,
      titles: true,
    })
    expect(checked('Show titles there')).toBe('true')
    mocks.call.mockResolvedValueOnce({ offered, on: other, sent: 'sent' })
    await change('Tablet')
    expect(mocks.call).toHaveBeenLastCalledWith('notifications::ways::set', {
      on: true,
      function_id: other.function_id,
      worker: other.worker,
    })
    expect(checked('Phone')).toBe('false')
    expect(checked('Tablet')).toBe('true')
    expect(checked('Show titles there')).toBe('false')
    mocks.call.mockResolvedValueOnce({ offered })
    await change('Tablet')
    expect(mocks.call).toHaveBeenLastCalledWith('notifications::ways::set', {
      on: false,
    })
    expect(test()).toBeUndefined()
  })

  it('a refused test says nothing about the first message or a later delivery', async () => {
    mocks.call.mockResolvedValue({ offered, on })
    await mount()
    mocks.call.mockResolvedValueOnce({ offered, on, sent: 'refused' })
    await act(async () => test()?.click())
    expect(status()).toBe('It did not take the message.')
    mocks.call.mockResolvedValueOnce({ offered, on: other, sent: 'sent' })
    await act(async () => test()?.click())
    expect(status()).toBeUndefined()
    expect(checked('Tablet')).toBe('true')
  })

  it('keeps an absent worker separate from its replacement and follows the switch', async () => {
    const replacement = { ...way, worker: 'different', name: 'Replacement' }
    mocks.call.mockResolvedValue({ offered: [replacement], on })
    await mount()
    expect(checked('Phone')).toBe('true')
    expect(checked('Replacement')).toBe('false')
    expect(toggle('Show titles there')?.hasAttribute('data-disabled')).toBe(
      true,
    )
    mocks.call.mockResolvedValue({ offered: [replacement] })
    await act(async () => emit({ before: on, why: 'other-worker' }))
    expect(toggle('Phone')).toBeNull()
    expect(test()).toBeUndefined()
    mocks.call.mockResolvedValue({ offered, on })
    await act(async () => {
      mocks.connection('reconnecting')
      mocks.connection('connected')
    })
    expect(checked('Phone')).toBe('true')
  })

  it('rereads after a failed write and keeps the last answer if reading also fails', async () => {
    await mount()
    mocks.call
      .mockRejectedValueOnce(new Error())
      .mockResolvedValue({ offered, on })
    await change('Phone')
    expect(alert()).toBe(error)
    expect(mocks.call).toHaveBeenLastCalledWith('notifications::ways::list', {})
    expect(checked('Phone')).toBe('true')
    mocks.call.mockRejectedValue(new Error())
    await change('Show titles there')
    expect(alert()).toBe(error)
    expect(checked('Show titles there')).toBe('false')
  })

  it('retries an unreadable list without claiming nobody offers a way', async () => {
    vi.useFakeTimers()
    mocks.call.mockResolvedValueOnce({ bad: true })
    await mount()
    expect(alert()).toBe(error)
    expect(host.textContent).not.toContain('No worker')
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000)
    })
    expect(alert()).toBeUndefined()
    expect(checked('Phone')).toBe('false')
  })
})

describe('quiet hours for ways', () => {
  it('sets both times in this zone, passes only chosen topics and can clear the hours', async () => {
    await mount()
    mocks.call.mockResolvedValueOnce({ offered, quiet: hours })
    await change('Quiet hours')
    expect(mocks.call).toHaveBeenLastCalledWith('notifications::ways::quiet', {
      quiet: { ...hours, but: [] },
    })
    expect(checked(exception)).toBe('false')
    mocks.call.mockResolvedValueOnce({
      offered,
      quiet: { ...hours, but: ['needs-you'] },
    })
    await change(exception)
    expect(mocks.call).toHaveBeenLastCalledWith('notifications::ways::quiet', {
      quiet: { ...hours, but: ['needs-you'] },
    })
    await change('Quiet hours')
    expect(mocks.call).toHaveBeenLastCalledWith(
      'notifications::ways::quiet',
      {},
    )
    expect(toggle(exception)).toBeNull()
  })

  it('saves on blur, keeps focus and preserves other exceptions when editing', async () => {
    const quiet = {
      ...hours,
      time_zone: 'Europe/Lisbon',
      but: ['done', 'needs-you'],
    }
    mocks.call.mockResolvedValue({ offered, quiet })
    await mount()
    const [from, to] =
      host.querySelectorAll<HTMLInputElement>('input[type="time"]')
    expect(from.value).toBe('22:00')
    expect(to.value).toBe('07:00')
    const next = { ...quiet, from: '21:35', time_zone: timeZone() }
    mocks.call.mockResolvedValueOnce({ offered, quiet: next })
    await act(async () => {
      from.focus()
      Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        'value',
      )?.set?.call(from, next.from)
      from.dispatchEvent(new Event('input', { bubbles: true }))
    })
    expect(mocks.call).toHaveBeenCalledTimes(1)
    await act(async () => to.focus())
    expect(mocks.call).toHaveBeenLastCalledWith('notifications::ways::quiet', {
      quiet: next,
    })
    expect(document.activeElement).toBe(to)
    await change(exception)
    expect(mocks.call).toHaveBeenLastCalledWith('notifications::ways::quiet', {
      quiet: { ...next, but: ['done'] },
    })
  })
})
