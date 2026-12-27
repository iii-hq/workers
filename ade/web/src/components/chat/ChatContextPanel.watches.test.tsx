// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import { resetFoldedGroups } from '@/lib/context-groups'
import type { SystemMessage } from '@/types/chat'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({ call: vi.fn(), observe: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () =>
    Promise.resolve({ call: mocks.call, observe: mocks.observe }),
}))

import { ChatContextPanel } from './ChatContextPanel'

/** The made-up worker `parcels` keeps the standard; each verb can fail. */
let answers: Record<string, unknown>
/** What a call is rejected with, as the SDK does it: an object of the wire. */
let fails: Record<string, { code: string; message: string }>
const ACTIVE = {
  watch_id: 'w1',
  parcel: 'P-77',
  status: 'active',
  snapshot: { state: 'out_for_delivery' },
}
const ENDED = {
  ...ACTIVE,
  status: 'completed',
  stopped_because: 'done',
  snapshot: { state: 'delivered' },
}

const observer = (
  id: string,
  extra: Partial<SessionObserverInfo> = {},
): SessionObserverInfo => ({
  id,
  functionId: 'parcels::parcel::on-event',
  args: { watch_id: 'w1' },
  delivery: { kind: 'notify' },
  action: 'The parcel needs you',
  ...extra,
})

/** What the chat holds once an observer delivered and is gone. */
const delivered = (observer_id: string): SystemMessage =>
  ({
    id: `e_obsfired_${observer_id}_1`,
    role: 'system',
    kind: 'observer-fired',
    content: 'fired',
    createdAt: 1,
    observer: {
      observer_id,
      target: 'harness::send',
      function_id: 'parcels::parcel::on-event',
      args: { watch_id: 'w1' },
      action: 'The parcel needs you',
      once: true,
      retired: true,
      retirement_reason: 'once_consumed',
      fired_at: 1,
    },
  }) as SystemMessage

let root: Root
let container: HTMLElement

async function render({
  observers = [observer('o1')],
  observerEvents = [],
  active = true,
}: {
  observers?: SessionObserverInfo[]
  observerEvents?: SystemMessage[]
  active?: boolean
} = {}) {
  await act(async () => {
    root.render(
      <TooltipProvider delay={0}>
        <ChatContextPanel
          conversation={{
            id: 's1',
            title: 's1',
            model: null,
            messages: [],
            createdAt: 1,
            updatedAt: 1,
          }}
          conversations={[]}
          connectionState="connected"
          observers={observers}
          observerEvents={observerEvents}
          observersListed
          onDisposeObserver={vi.fn()}
          onOpenConversation={vi.fn()}
          shellAvailable={false}
          githubAvailable={false}
          active={active}
        />
      </TooltipProvider>,
    )
  })
  await settle()
}

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })

const click = async (element: Element | null | undefined) => {
  expect(element).toBeTruthy()
  await act(async () => (element as HTMLElement).click())
  await settle()
}

const watchRows = () =>
  [...container.querySelectorAll('[data-watch-row]')] as HTMLElement[]
const observerRows = () => container.querySelectorAll('[data-observer-row]')
const callsOf = (id: string) => mocks.call.mock.calls.filter(([f]) => f === id)
const dialog = () => document.querySelector('[role="alertdialog"]')
const confirm = () =>
  click(
    dialog()?.querySelector('[data-slot="dialog-footer"] button:last-child'),
  )

beforeEach(() => {
  window.localStorage.clear()
  resetFoldedGroups()
  fails = {}
  answers = {
    'parcels::parcel::watch-status': ACTIVE,
    'parcels::parcel::unwatch': {
      ...ACTIVE,
      status: 'stopped',
      stopped_because: 'unwatched',
    },
    'harness::observers::dispose': { removed: true },
  }
  mocks.observe.mockReset()
  mocks.call.mockReset()
  mocks.call.mockImplementation((id: string) => {
    if (fails[id]) return Promise.reject(fails[id])
    const answer = answers[id]
    return answer === undefined || answer instanceof Error
      ? Promise.reject(answer ?? new Error(`no function ${id}`))
      : Promise.resolve(answer)
  })
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(async () => {
  vi.restoreAllMocks()
  await act(async () => root.unmount())
  vi.useRealTimers()
  document.body.innerHTML = ''
})

describe('a watch in the Observers section', () => {
  it('says what is being watched, for a worker the console never heard of', async () => {
    await render({ observers: [observer('o1', { namespace: 'home' })] })
    expect(watchRows().map((row) => row.textContent)).toEqual([
      'Watching P-77out for delivery',
    ])
    expect(observerRows()).toHaveLength(0)
    expect(callsOf('parcels::parcel::watch-status')).toEqual([
      [
        'parcels::parcel::watch-status',
        { watch_id: 'w1' },
        { timeoutMs: 15_000, namespace: 'home' },
      ],
    ])
  })

  it('leaves the observer’s row when watch-status is missing', async () => {
    delete answers['parcels::parcel::watch-status']
    await render()
    expect(watchRows()).toHaveLength(0)
    expect(observerRows()).toHaveLength(1)
    expect(container.textContent).toContain('The parcel needs you')
  })

  it('is still watching while its observer has delivered and none is back yet', async () => {
    await render({ observers: [], observerEvents: [delivered('o1')] })
    expect(watchRows()).toHaveLength(1)
    expect(watchRows()[0].dataset.watchRow).toBe('live')
  })

  it('is one row, however often the chat observed it again', async () => {
    await render({
      observers: [observer('o3')],
      observerEvents: [delivered('o1'), delivered('o2')],
    })
    expect(watchRows()).toHaveLength(1)
    expect(observerRows()).toHaveLength(0)
  })

  it('is one row after a reload, when the records do not say the namespace', async () => {
    await render({
      observers: [observer('o2', { namespace: 'home' })],
      observerEvents: [delivered('o1')],
    })
    expect(watchRows()).toHaveLength(1)
    expect(observerRows()).toHaveLength(0)
    expect(callsOf('parcels::parcel::watch-status')).toHaveLength(1)
  })

  it('asks again once an observer says in which namespace the worker is', async () => {
    mocks.call.mockImplementation((_id: string, _payload, options) =>
      options.namespace === 'home'
        ? Promise.resolve(ACTIVE)
        : Promise.reject({ code: 'function_not_found', message: 'not here' }),
    )
    const observerEvents = [delivered('o1')]
    await render({ observers: [], observerEvents })
    expect(watchRows()).toHaveLength(0)
    await render({
      observers: [observer('o2', { namespace: 'home' })],
      observerEvents,
    })
    expect(watchRows()).toHaveLength(1)
    expect(observerRows()).toHaveLength(0)
  })

  it('reads once more after a read that failed, and not while it is out of sight', async () => {
    // It goes on by itself, so that what waits for a moment still gets it.
    vi.useFakeTimers({
      toFake: ['setTimeout', 'clearTimeout'],
      shouldAdvanceTime: true,
    })
    const pass = (ms: number) =>
      act(async () => {
        await vi.advanceTimersByTimeAsync(ms)
      })
    const reads = () => callsOf('parcels::parcel::watch-status').length
    const show = (n: number, active = true) =>
      render({
        observers: [],
        observerEvents: Array.from({ length: n }, (_, i) => delivered(`o${i}`)),
        active,
      })
    await show(1)
    fails['parcels::parcel::watch-status'] = { code: 'timeout', message: '' }
    await show(2)
    expect(watchRows()[0].textContent).toContain('cannot be read now')
    const failed = reads()
    delete fails['parcels::parcel::watch-status']
    await pass(60_000)
    expect(reads()).toBe(failed + 1)
    expect(watchRows()[0].textContent).toBe('Watching P-77out for delivery')

    fails['parcels::parcel::watch-status'] = { code: 'timeout', message: '' }
    await show(3)
    const seen = reads()
    await show(3, false)
    await pass(60_000)
    expect(reads()).toBe(seen)
    await show(3)
    expect(reads()).toBe(seen + 1)
  })

  it('keeps its row while the worker does not answer, and drops a watch the worker does not know', async () => {
    const reread = (n: number) =>
      render({
        observers: [],
        observerEvents: Array.from({ length: n }, (_, i) => delivered(`o${i}`)),
      })
    await reread(1)
    // The SDK rejects with the wire's object, not with an Error.
    fails['parcels::parcel::watch-status'] = {
      code: 'function_not_found',
      message: 'Function parcels::parcel::watch-status not found',
    }
    await reread(2)
    expect(watchRows().map((row) => row.textContent)).toEqual([
      'Watching P-77out for delivery · its state cannot be read now',
    ])
    fails['parcels::parcel::watch-status'] = {
      code: 'invocation_failed',
      message: 'watch not found',
    }
    await reread(3)
    expect(watchRows()).toHaveLength(0)
    expect(observerRows()).toHaveLength(3)
  })

  it('stands before what has ended, also with no observer for the moment', async () => {
    mocks.call.mockImplementation((_id: string, { watch_id }) =>
      Promise.resolve({
        ...(watch_id === 'w4' ? ACTIVE : ENDED),
        parcel: watch_id,
      }),
    )
    const events = ['w1', 'w2', 'w3', 'w4'].map((watch_id) => {
      const event = delivered(`o-${watch_id}`)
      return {
        ...event,
        observer: { ...event.observer, args: { watch_id } },
      } as SystemMessage
    })
    await render({ observers: [], observerEvents: events })
    expect(watchRows()[0].textContent).toContain('Watching w4')
  })

  it('is read again when it is observed anew: a watch can go on after it ended', async () => {
    answers['parcels::parcel::watch-status'] = ENDED
    const observerEvents = [delivered('o1')]
    await render({ observers: [], observerEvents })
    expect(callsOf('parcels::parcel::watch-status')).toHaveLength(1)
    answers['parcels::parcel::watch-status'] = ACTIVE
    await render({ observers: [observer('o2')], observerEvents })
    expect(callsOf('parcels::parcel::watch-status')).toHaveLength(2)
    expect(watchRows()).toHaveLength(1)
    expect(watchRows()[0].textContent).not.toContain('delivered')
    // The same ones again are no reason.
    await render({ observers: [observer('o2')], observerEvents })
    expect(callsOf('parcels::parcel::watch-status')).toHaveLength(2)
  })

  it('is not read again for the event of another observer', async () => {
    await render()
    const tick = delivered('o9')
    await render({
      observerEvents: [
        {
          ...tick,
          observer: { ...tick.observer, function_id: 'cron::on-tick' },
        } as SystemMessage,
      ],
    })
    expect(callsOf('parcels::parcel::watch-status')).toHaveLength(1)
  })

  it('reads when it comes into sight and when the event arrives, and observes nothing itself', async () => {
    await render({ active: false })
    expect(callsOf('parcels::parcel::watch-status')).toHaveLength(0)
    await render()
    await render()
    expect(callsOf('parcels::parcel::watch-status')).toHaveLength(1)

    answers['parcels::parcel::watch-status'] = ENDED
    await render({ observers: [], observerEvents: [delivered('o1')] })
    expect(callsOf('parcels::parcel::watch-status')).toHaveLength(2)
    expect(watchRows()[0].textContent).toBe('Watched P-77Ended: delivered')
    expect(watchRows()[0].querySelector('[role="switch"]')).toBeNull()
    expect(mocks.observe).not.toHaveBeenCalled()
  })
})

describe('turning a watch off', () => {
  const open = async () => {
    await render()
    await click(watchRows()[0].querySelector('[role="switch"]'))
    expect(dialog()?.textContent).toContain('Stop watching P-77?')
  }

  it('ends the watch first, then removes the observer', async () => {
    await open()
    await confirm()
    const order = mocks.call.mock.calls
      .map(([id, payload]) => [id, payload])
      .filter(([id]) => /unwatch|dispose/.test(id as string))
    expect(order).toEqual([
      ['parcels::parcel::unwatch', { watch_id: 'w1' }],
      ['harness::observers::dispose', { observer_id: 'o1', session_id: 's1' }],
    ])
    expect(watchRows()[0].textContent).toBe(
      'Watched P-77Ended: it was turned off',
    )
  })

  it('stays off when a read from before the stop is answered after it', async () => {
    // Its observer stays, so nothing else reads it again.
    answers['harness::observers::dispose'] = new Error('no network')
    const slow: ((state: unknown) => void)[] = []
    await open()
    const answer = mocks.call.getMockImplementation()
    mocks.call.mockImplementation((id: string, ...rest) =>
      id === 'parcels::parcel::watch-status'
        ? new Promise((resolve) => slow.push(resolve))
        : answer?.(id, ...rest),
    )
    await act(async () => void window.dispatchEvent(new Event('focus')))
    expect(slow).toHaveLength(1)
    await confirm()
    expect(watchRows()[0].dataset.watchRow).toBe('ended')
    slow[0](ACTIVE)
    await settle()
    expect(watchRows()[0].dataset.watchRow).toBe('ended')
    // One that is asked after it counts again.
    await act(async () => void window.dispatchEvent(new Event('focus')))
    slow[1](ACTIVE)
    await settle()
    expect(watchRows()[0].dataset.watchRow).toBe('live')
  })

  it('keeps the observer when the watch cannot be stopped', async () => {
    answers['parcels::parcel::unwatch'] = new Error('store is locked')
    await open()
    await confirm()
    expect(dialog()?.textContent).toContain(
      'Still watching, and this chat is still told: store is locked',
    )
    expect(callsOf('harness::observers::dispose')).toHaveLength(0)
    expect(watchRows()[0].dataset.watchRow).toBe('live')
  })

  it('goes on when the watch ended and only the answer was lost', async () => {
    await open()
    answers['parcels::parcel::unwatch'] = new Error('timeout')
    answers['parcels::parcel::watch-status'] = {
      ...ACTIVE,
      status: 'stopped',
      stopped_because: 'unwatched',
    }
    await confirm()
    expect(callsOf('harness::observers::dispose')).toHaveLength(1)
    expect(watchRows()[0].dataset.watchRow).toBe('ended')
  })

  it('does not say it is still watching when nobody can tell', async () => {
    await open()
    answers['parcels::parcel::unwatch'] = new Error('timeout')
    answers['parcels::parcel::watch-status'] = new Error('timeout')
    await confirm()
    expect(dialog()?.textContent).toContain(
      'Could not confirm that it stopped: timeout',
    )
    expect(callsOf('harness::observers::dispose')).toHaveLength(0)
  })

  it('removes every observer of the watch', async () => {
    await render({ observers: [observer('o1'), observer('o2')] })
    await click(watchRows()[0].querySelector('[role="switch"]'))
    await confirm()
    expect(callsOf('harness::observers::dispose')).toHaveLength(2)
  })

  it('believes the worker, not the words of the error, that it goes on', async () => {
    await open()
    fails['parcels::parcel::unwatch'] = {
      code: 'invocation_failed',
      message: 'webhook not found',
    }
    await confirm()
    expect(dialog()?.textContent).toContain('Still watching')
    expect(callsOf('harness::observers::dispose')).toHaveLength(0)
  })

  it('removes nothing when the worker answers something else than an end', async () => {
    for (const answer of [null, { ok: true }, ACTIVE]) {
      answers['parcels::parcel::unwatch'] = answer
      await open()
      await confirm()
      expect(dialog()?.textContent).toContain('Still watching')
      expect(callsOf('harness::observers::dispose')).toHaveLength(0)
      await click(
        dialog()?.querySelector(
          '[data-slot="dialog-footer"] button:first-child',
        ),
      )
    }
  })

  it('takes a watch for gone only when the worker says so about the watch', async () => {
    await open()
    fails['parcels::parcel::unwatch'] = {
      code: 'invocation_failed',
      message: 'webhook not found',
    }
    for (const failure of [
      { code: 'timeout', message: 'no answer' },
      { code: 'invocation_failed', message: 'webhook not found' },
      { code: 'not_found', message: 'repository not found' },
    ]) {
      fails['parcels::parcel::watch-status'] = failure
      await confirm()
      expect(dialog()?.textContent).toContain(
        'Could not confirm that it stopped: webhook not found',
      )
      expect(callsOf('harness::observers::dispose')).toHaveLength(0)
    }
    fails['parcels::parcel::watch-status'] = {
      code: 'watch_not_found',
      message: 'no watch w1 here',
    }
    await confirm()
    expect(callsOf('harness::observers::dispose')).toHaveLength(1)
  })

  it('goes on when the worker has forgotten the watch', async () => {
    await open()
    fails['parcels::parcel::unwatch'] = {
      code: 'invocation_failed',
      message: 'watch not found',
    }
    fails['parcels::parcel::watch-status'] = fails['parcels::parcel::unwatch']
    await confirm()
    expect(callsOf('harness::observers::dispose')).toHaveLength(1)
  })

  it('keeps its place and its dialog until the observer is gone too', async () => {
    mocks.call.mockImplementation((id: string, payload) =>
      id === 'harness::observers::dispose'
        ? Promise.reject({ code: 'timeout', message: 'no answer' })
        : Promise.resolve({
            ...ACTIVE,
            parcel: payload.watch_id,
            ...(id.endsWith('unwatch')
              ? { status: 'stopped', stopped_because: 'unwatched' }
              : {}),
          }),
    )
    // Five are more than show at once.
    await render({
      observers: ['w1', 'w2', 'w3', 'w4', 'w5'].map((watch_id) =>
        observer(`o-${watch_id}`, { args: { watch_id } }),
      ),
    })
    await click(watchRows()[0].querySelector('[role="switch"]'))
    await confirm()
    expect(dialog()?.textContent).toContain(
      'The watch is off, but its observer is still listed',
    )
  })

  it('says the watch is off when only the observer stayed, and retries that alone', async () => {
    answers['harness::observers::dispose'] = new Error('no answer')
    await open()
    await confirm()
    expect(dialog()?.textContent).toContain(
      'The watch is off, but its observer is still listed: no answer',
    )
    answers['harness::observers::dispose'] = { removed: true }
    await confirm()
    expect(callsOf('parcels::parcel::unwatch')).toHaveLength(1)
    expect(callsOf('harness::observers::dispose')).toHaveLength(2)
  })
})
