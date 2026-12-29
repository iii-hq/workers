// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { stackedToast, ToastProvider, toastManager } from './Toast'
import type { StackedToastOptions } from './toast-helpers'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const copy = vi.hoisted(() => vi.fn(async (_text: string) => true))
vi.mock('@/lib/clipboard', () => ({ copyTextToClipboard: copy }))

const LONG = `fatal: could not read from the remote repository. ${'Please check the address. '.repeat(8)}`

let root: Root
let ids: string[] = []

const pass = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })
const mount = async () => {
  await act(async () => root.render(<ToastProvider>{null}</ToastProvider>))
  await pass(50)
}
const add = async (
  message: Partial<StackedToastOptions> & { id?: string; onClose?: () => void },
) => {
  const { id, onClose, ...options } = message
  const added = toastManager.add({
    ...stackedToast({ type: 'info', title: 'Hello', timeout: 0, ...options }),
    ...(id && { id }),
    onClose,
  })
  ids.push(added)
  await pass(50)
  return added
}
const update = async (id: string, options: StackedToastOptions) => {
  toastManager.update(id, stackedToast(options))
  await pass(50)
}

/** With a related element Base UI skips it: jsdom's window isn't the target it expects. */
const turn = (event: 'blur' | 'focus') =>
  act(async () => {
    window.dispatchEvent(
      new FocusEvent(event, { relatedTarget: document.body }),
    )
  })
const messages = () => [
  ...document.querySelectorAll<HTMLElement>(
    '[role="region"][aria-label="Notifications"] [role="dialog"], [role="region"][aria-label="Notifications"] [role="alertdialog"]',
  ),
]
const titles = () =>
  messages().map((message) => message.querySelector('h2')?.textContent)
const button = (label: string) =>
  [...document.querySelectorAll('button')].find(
    (candidate) =>
      candidate.textContent === label ||
      candidate.getAttribute('aria-label') === label,
  )
const click = async (label: string) => {
  const found = button(label)
  if (!found) throw new Error(`no button "${label}"`)
  await act(async () => found.click())
  await pass(50)
}
const description = () => document.querySelector('[role="region"] p')

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] })
  vi.spyOn(document, 'hasFocus').mockReturnValue(true)
  copy.mockClear()
  const host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  for (const id of ids) toastManager.close(id)
  ids = []
  await pass(1_000)
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('a message in the corner', () => {
  it('shows one that was added before the provider was there', async () => {
    await add({ title: 'Added early' })
    expect(titles()).toEqual([])
    await mount()
    expect(titles()).toEqual(['Added early'])
  })

  it('changes in place, and keeps nothing of what it said before', async () => {
    await mount()
    const id = await add({
      type: 'loading',
      title: 'Cloning notes',
      description: 'Receiving objects, 40%',
      actionProps: { children: 'Stop' },
      data: { secondaryActionProps: { children: 'Hide' } },
    })
    const drawn = messages()[0]
    await update(id, {
      type: 'loading',
      title: 'Cloning notes',
      description: 'Receiving objects, 80%',
      actionProps: { children: 'Stop' },
    })
    expect(messages()).toEqual([drawn])
    expect(description()?.textContent).toBe('Receiving objects, 80%')
    expect(button('Stop')).toBeDefined()

    await update(id, { type: 'success', title: 'Cloned notes' })
    expect(messages()).toEqual([drawn])
    expect(titles()).toEqual(['Cloned notes'])
    expect(description()).toBeNull()
    expect(button('Stop')).toBeUndefined()
    expect(button('Hide')).toBeUndefined()
  })

  it('leaves one alone that was closed, unless it is added again', async () => {
    await mount()
    const id = await add({ id: 'clone', title: 'Cloning notes' })
    await click('Dismiss notification')
    await pass(1_000)
    await update(id, { type: 'loading', title: 'Still cloning' })
    expect(titles()).toEqual([])
    await add({ id: 'clone', title: 'Cloning failed' })
    expect(titles()).toEqual(['Cloning failed'])
  })

  it('is read out at once where it is urgent', async () => {
    await mount()
    await add({ title: 'Cloning failed', priority: 'high' })
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      'Cloning failed',
    )
  })

  it.each(['error', 'info', 'loading', 'success', 'warning'] as const)(
    'has the icon of its kind: %s',
    async (type) => {
      await mount()
      await add({ type })
      const icon = () => document.querySelector('[data-slot="toast-icon"]')
      expect(icon()?.querySelector('svg')).toBeTruthy()
      await add({ type, data: { leadingIcon: <i>mine</i> } })
      expect(icon()?.textContent).toBe('mine')
    },
  )
})

describe('how long it stays', () => {
  it('stays until it is closed with a timeout of 0, else goes by itself', async () => {
    await mount()
    const onClose = vi.fn()
    await add({ title: 'Stays', onClose })
    await add({ title: 'Goes', timeout: undefined })
    await pass(6_000)
    expect(titles()).toEqual(['Stays'])
    await pass(3_600_000)
    expect(titles()).toEqual(['Stays'])
    expect(onClose).not.toHaveBeenCalled()
    await click('Dismiss notification')
    await pass(1_000)
    expect(titles()).toEqual([])
    expect(onClose).toHaveBeenCalledTimes(1)
  })

  it('does not go from under the pointer, however long it was there', async () => {
    await mount()
    await add({ title: 'Seen', data: { dismissAfterVisibleMs: 5_000 } })
    const over = (target: Element) =>
      act(async () => {
        target.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))
      })
    await pass(4_800)
    await over(messages()[0])
    await pass(20_000)
    expect(titles()).toEqual(['Seen'])
    await over(document.body)
    await pass(5_500)
    expect(titles()).toEqual([])
  })

  it('counts only the time in front of the person, from the last update', async () => {
    await mount()
    const message: StackedToastOptions = {
      type: 'info',
      title: 'Done',
      timeout: 0,
      data: { dismissAfterVisibleMs: 5_000 },
    }
    const id = await add(message)
    await pass(3_000)
    vi.mocked(document.hasFocus).mockReturnValue(false)
    await turn('blur')
    await pass(60_000)
    expect(titles()).toEqual(['Done'])
    vi.mocked(document.hasFocus).mockReturnValue(true)
    await turn('focus')
    await pass(1_000)
    await update(id, message)
    await pass(4_000)
    expect(titles()).toEqual(['Done'])
    await pass(2_000)
    expect(titles()).toEqual([])
  })
})

describe('what can be done with it', () => {
  it('has its buttons, and stays when one is used', async () => {
    await mount()
    const used: string[] = []
    const does = (children: string) => ({
      children,
      onClick: () => used.push(children),
    })
    await add({
      actionProps: does('Try again'),
      data: {
        secondaryActionProps: does('Remove'),
        additionalActions: [{ id: 'log', props: does('Open log') }],
      },
    })
    for (const label of ['Try again', 'Remove', 'Open log']) await click(label)
    expect(used).toEqual(['Try again', 'Remove', 'Open log'])
    expect(titles()).toEqual(['Hello'])
  })

  describe('goes by itself although an update took away the button', () => {
    const over = (target: Element) =>
      act(async () => {
        target.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))
      })
    const cloning = async () => {
      await mount()
      const id = await add({
        type: 'loading',
        title: 'Cloning notes',
        actionProps: { children: 'Stop' },
      })
      const stop = button('Stop')
      if (!stop) throw new Error('no "Stop"')
      const done = () => update(id, { type: 'success', title: 'Cloned notes' })
      return { stop, done }
    }

    it('the pointer was on', async () => {
      const { stop, done } = await cloning()
      await over(stop)
      await done()
      // Still on the message: it waits.
      await over(messages()[0])
      await pass(6_000)
      expect(titles()).toEqual(['Cloned notes'])
      await over(document.body)
      await pass(6_000)
      expect(titles()).toEqual([])
    })

    it('a finger was on', async () => {
      const { stop, done } = await cloning()
      await act(async () => {
        const tap = new MouseEvent('pointerdown', { bubbles: true })
        Object.assign(tap, { pointerType: 'touch' })
        stop.dispatchEvent(tap)
        const up = new MouseEvent('pointerup', { bubbles: true })
        Object.assign(up, { pointerType: 'touch' })
        stop.dispatchEvent(up)
      })
      await over(stop)
      await done()
      await pass(6_000)
      expect(titles()).toEqual([])
    })

    it('the focus was on', async () => {
      const { stop, done } = await cloning()
      await act(async () => stop.focus())
      await pass(6_000)
      expect(titles()).toEqual(['Cloning notes'])
      await done()
      await pass(6_000)
      expect(titles()).toEqual([])
    })
  })

  it('opens a long error, and copies all of it', async () => {
    await mount()
    await add({ type: 'error', description: LONG })
    expect(description()?.className).toContain('line-clamp-4')
    await click('Show more')
    expect(description()?.className).not.toContain('line-clamp-4')
    expect(button('Show less')?.getAttribute('aria-expanded')).toBe('true')
    await click('Copy error')
    expect(copy).toHaveBeenCalledWith(LONG)
    expect(button('Copied error')).toBeDefined()
    await pass(1_300)
    expect(button('Copy error')).toBeDefined()
    await click('Show less')
    expect(description()?.className).toContain('line-clamp-4')
  })

  it('does not say "copied" when it was not', async () => {
    await mount()
    copy.mockResolvedValueOnce(false)
    await add({
      type: 'error',
      description: 'No',
      data: { copyText: 'No, 42' },
    })
    await click('Copy error')
    expect(copy).toHaveBeenCalledWith('No, 42')
    expect(button('Copied error')).toBeUndefined()
  })

  it('cuts and copies nothing where the message says so, or is no error', async () => {
    await mount()
    await add({
      type: 'error',
      description: LONG,
      data: { fullDescription: true, hideCopyButton: true },
    })
    await add({ type: 'warning', description: LONG })
    expect(document.querySelector('.line-clamp-4')).toBeNull()
    expect(button('Show more')).toBeUndefined()
    expect(button('Copy error')).toBeUndefined()
  })

  it('has more behind "Show details"', async () => {
    await mount()
    await add({ data: { expandableContent: <ul>three files</ul> } })
    expect(document.querySelector('ul')).toBeNull()
    await click('Show details')
    expect(document.querySelector('ul')?.textContent).toBe('three files')
    await click('Hide details')
    expect(document.querySelector('ul')).toBeNull()
  })

  it('goes with Escape while the focus is in it, and only it', async () => {
    await mount()
    const heard = vi.fn()
    document.addEventListener('keydown', heard)
    await add({ actionProps: { children: 'Try again' } })
    const press = (target: Element | undefined) =>
      act(async () => {
        target?.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }),
        )
        await vi.advanceTimersByTimeAsync(1_000)
      })
    await press(document.body)
    expect(titles()).toEqual(['Hello'])
    expect(heard).toHaveBeenCalledTimes(1)
    await act(async () => button('Try again')?.focus())
    await press(button('Try again'))
    expect(titles()).toEqual([])
    expect(heard).toHaveBeenCalledTimes(1)
    document.removeEventListener('keydown', heard)
  })
})

describe('several', () => {
  it('are one stack: the newest in front, the others behind it', async () => {
    await mount()
    const readable = { first: vi.fn(), second: vi.fn() }
    await add({ title: 'First', data: { onReadable: readable.first } })
    expect(readable.first.mock.calls).toEqual([[true]])
    await add({ title: 'Second', data: { onReadable: readable.second } })
    expect(titles()).toEqual(['Second', 'First'])
    const contents = [...document.querySelectorAll('[data-toast-content]')]
    expect(
      contents.map(({ className }) =>
        className.includes('not-data-expanded:opacity-0'),
      ),
    ).toEqual([false, true])
    expect(readable.first.mock.calls).toEqual([[true], [false]])
    expect(readable.second.mock.calls).toEqual([[true]])

    // Closing the one in front brings the other forward.
    await click('Dismiss notification')
    await pass(1_000)
    expect(titles()).toEqual(['First'])
    expect(readable.second.mock.calls).toEqual([[true], [false]])
    expect(readable.first.mock.lastCall).toEqual([true])
  })
})
