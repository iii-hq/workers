// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { registerExtConfigForm, setUiAssetsStatus } from '@/lib/ui-slots'
import type { ConfigFormProps } from '@/types/injectable-ui'
import { WorkerEditor } from './WorkerEditor'

const harness = vi.hoisted(() => ({ valueLoading: false }))

vi.mock('./hooks', () => ({
  useConfigurationValue: () => ({
    data: harness.valueLoading ? undefined : VALUE,
    isLoading: harness.valueLoading,
    isError: false,
  }),
  useSetConfiguration: () => ({ mutate: vi.fn() }),
}))

const VALUE = { limit: 3 }
const ENTRY = {
  id: 'default-mywork',
  name: 'My work',
  description: '',
  schema: { type: 'object' },
  metadata: { ui_form: 'mywork' },
}

/** Draws the field a settings link points to, as a worker's form does. */
function LimitForm({ value }: ConfigFormProps) {
  return (
    <input
      id="configuration-field-limit"
      aria-label="limit"
      readOnly
      value={String((value as typeof VALUE).limit)}
    />
  )
}

const entryOf = (path = 'mywork/settings.js') => ({
  configurationId: 'mywork',
  layout: 'contained' as const,
  scope: 'mywork',
  path,
})

let container: HTMLDivElement
let root: Root
let cleanups: Array<() => void>

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
  cleanups = []
  harness.valueLoading = false
  setUiAssetsStatus('ready')
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  for (const cleanup of cleanups) cleanup()
  container.remove()
  window.location.hash = ''
  setUiAssetsStatus('unavailable')
})

const render = async () =>
  await act(async () => {
    root.render(<WorkerEditor entry={ENTRY} onDirtyChange={() => undefined} />)
  })

const limit = () =>
  container.querySelector<HTMLInputElement>('#configuration-field-limit')

/** What the loader registers for a `form` asset nobody has opened. */
function registerUnopened(load: () => Promise<boolean>) {
  cleanups.push(
    registerExtConfigForm({ ...entryOf(), component: () => null, load }),
  )
}

const registerReal = () =>
  cleanups.push(registerExtConfigForm({ ...entryOf(), component: LimitForm }))

describe('WorkerEditor with a form that loads on opening', () => {
  it('loads the form once, and draws it with the value when it is there', async () => {
    let arrive: (done: boolean) => void = () => undefined
    const load = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          arrive = resolve
        }),
    )
    registerUnopened(load)
    await render()
    expect(load).toHaveBeenCalledOnce()
    expect(limit()).toBeNull()
    expect(container.textContent).not.toContain('Could not load')

    await act(async () => {
      registerReal()
      arrive(true)
    })
    expect(limit()?.value).toBe('3')
    expect(load).toHaveBeenCalledOnce()
  })

  it('asks for the form beside the value, and shows a skeleton until both are there', async () => {
    harness.valueLoading = true
    let arrive: () => void = () => undefined
    const load = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          arrive = () => {
            registerReal()
            resolve(true)
          }
        }),
    )
    registerUnopened(load)
    const waiting = () =>
      container.querySelector('[data-slot="skeleton"], .animate-pulse')
    await render()
    // The value is still on its way: the form does not wait for it.
    expect(load).toHaveBeenCalledOnce()
    expect(waiting()).not.toBeNull()
    harness.valueLoading = false
    await render()
    expect(waiting()).not.toBeNull()
    expect(limit()).toBeNull()
    await act(async () => arrive())
    expect(waiting()).toBeNull()
    expect(limit()?.value).toBe('3')
  })

  it('offers another try when the form cannot be loaded', async () => {
    const load = vi
      .fn<() => Promise<boolean>>()
      .mockResolvedValueOnce(false)
      .mockImplementationOnce(async () => {
        registerReal()
        return true
      })
    registerUnopened(load)
    await render()
    expect(container.textContent).toContain(
      "Could not load this worker's settings",
    )
    const again = [...container.querySelectorAll('button')].find(
      (button) => button.textContent === 'Try again',
    )
    await act(async () => again?.click())
    expect(load).toHaveBeenCalledTimes(2)
    expect(container.textContent).not.toContain('Could not load')
    expect(limit()?.value).toBe('3')
  })

  it('keeps "Try again" when an older load of a replaced form ends after it', async () => {
    let endOld: (done: boolean) => void = () => undefined
    registerUnopened(
      () =>
        new Promise<boolean>((resolve) => {
          endOld = resolve
        }),
    )
    await render()
    // The worker restarts: its form is offered afresh, and fails.
    await act(async () => {
      cleanups.pop()?.()
      registerUnopened(async () => false)
    })
    expect(container.textContent).toContain('Try again')
    await act(async () => endOld(false))
    expect(container.textContent).toContain('Try again')
  })

  it('focuses the linked field once the form that draws it has loaded', async () => {
    Element.prototype.scrollIntoView ??= () => undefined
    window.location.hash = '#/configuration/workers/default-mywork/limit'
    let arrive: (done: boolean) => void = () => undefined
    registerUnopened(
      () =>
        new Promise<boolean>((resolve) => {
          arrive = resolve
        }),
    )
    await render()
    // Frames pass before the form is there: the first look finds no field.
    const frame = () => new Promise((resolve) => requestAnimationFrame(resolve))
    await frame()
    await frame()
    expect(limit()).toBeNull()
    await act(async () => {
      registerReal()
      arrive(true)
    })
    await vi.waitFor(() => expect(document.activeElement).toBe(limit()))
  })
})
