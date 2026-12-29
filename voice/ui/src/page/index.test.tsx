// @vitest-environment jsdom

import type { Host, PanelContextEvent } from '@iii-dev/console-ui'
import { Activity, act, type ComponentProps, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import type { Choices } from '../lib/choices'
import { DictationController } from '../lib/dictation'
import { VoicePage } from './index'

vi.mock('@iii-dev/console-ui', () => {
  const wrap = ({ children }: { children: ReactNode }) => <>{children}</>
  return {
    Input: ({ onChange, preserveCase: _, ...props }: Omit<ComponentProps<'input'>, 'onChange'> & {
      onChange: (text: string) => void
      preserveCase?: boolean
    }) => <input {...props} onChange={(event) => onChange(event.target.value)} />,
    PageShell: wrap, PageBody: wrap, PageSidebar: wrap, PageMain: wrap,
    PageHeader: ({ description }: { description: ReactNode }) => <header>{description}</header>,
    ShadcnCard: wrap, ShadcnBadge: wrap, ShadcnInput: 'input', ShadcnTextarea: 'textarea',
    ShadcnButton: 'button', IconButton: () => null, ShadcnCheckbox: () => null,
    StatusDot: () => null, StatusPanel: () => null, Selector: () => null, Skeleton: () => null,
    WorkerConfigurationDialog: () => null, ConfirmDialog: () => null,
  }
})

vi.mock('../ui/option-select', () => ({
  OptionSelect: ({ options, onChange, ...props }: {
    options: { value: string; label: string }[]
    onChange: (value: string) => void
  }) => (
    <select {...props} onChange={(event) => onChange(event.target.value)}>
      {options.map(({ value, label }) => <option key={value} value={value}>{label}</option>)}
    </select>
  ),
}))

const models = {
  models: [{ id: 'live', name: 'English', installed: true, size_bytes: 10, languages: ['en'] }],
  models_dir: '/models',
}
const choices: Choices = {
  memory: { unload_after_minutes: 10, loaded: [] },
  listening: { ready: false, chosen: null, options: [] },
  reading: { ready: false, chosen: null, options: [] },
}
const report = { stt: { backend: 'local', live_model: 'live' }, tts: { backend: 'off' } }

afterEach(() => {
  vi.unstubAllGlobals()
})

function mount(panelContext?: PanelContextEvent) {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const element = document.createElement('div')
  const root = createRoot(element)
  const observers: string[] = []
  const handlers = new Map<string, (event: unknown) => void>()
  const catalog = vi.fn(async () => models)
  const options = vi.fn(async () => choices)
  const doctor = vi.fn(async () => report)
  const save = vi.fn(async (_args: unknown) => ({ applied: true }))
  const config = vi.fn(async () => ({ tts: { router: { model: 'b::one', voice: 'custom' } } }))
  const setConfig = vi.fn(async (_args: unknown) => ({}))
  const host = {
    uiClasses: {},
    components: {
      SecretKeyField: ({ value, onChange }: { value?: string; onChange: (key: string) => void }) => (
        <button type="button" onClick={() => onChange('secret://MINE')}>{value ?? 'Choose'}</button>
      ),
    },
    iii: {
      browserId: 'tab',
      call: async (id: string, args: unknown) => {
        if (id === 'voice::models::list') return catalog()
        if (id === 'voice::choices::list') return options()
        if (id === 'voice::doctor') return doctor()
        if (id === 'voice::choices::set') return save(args)
        if (id === 'voice::configuration-id') return { id: 'voice' }
        if (id === 'configuration::get') return { value: await config() }
        if (id === 'configuration::set') return setConfig(args)
        if (id === 'router::models::list') return { models: [{ provider: 'b', id: 'two' }] }
        if (id === 'voice::dictation::list') return { sessions: [] }
        throw new Error(id)
      },
      on: (id: string, handler: (event: unknown) => void) => {
        handlers.set(id, handler)
        return () => handlers.delete(id)
      },
      observe: (source: string) => {
        observers.push(source)
        return () => observers.splice(observers.indexOf(source), 1)
      },
    },
  } as unknown as Host
  const controller = new DictationController(host)
  const start = vi.spyOn(controller, 'start').mockResolvedValue(undefined)
  const progress = (event: unknown) => {
    for (const [id, handle] of handlers) if (id.includes('model-progress')) handle(event)
  }
  const render = async (mode: 'visible' | 'hidden' | 'closed') => {
    await act(async () => root.render(mode === 'closed' ? null : (
      <Activity mode={mode}>
        <VoicePage host={host} controller={controller} panelContext={panelContext} panelSide="left" tabId="test" />
      </Activity>
    )))
    expect(observers.slice().sort()).toEqual(mode === 'visible' ? ['voice::on-choice', 'voice::on-model-progress'] : [])
    expect(handlers.size).toBe(mode === 'visible' ? 4 : 0)
  }
  const select = (section: string) => act(() => {
    const label = Array.from(element.querySelectorAll('.voice-nav-label')).find((node) => node.textContent === section)
    label!.closest('button')!.click()
  })
  return { element, render, catalog, options, doctor, save, config, setConfig, start, progress, select, close: () => act(() => root.unmount()) }
}

it('keeps the section and unsaved model path, with one observer per source on return', async () => {
  const page = mount()
  try {
    await page.render('visible')
    expect(page.catalog).toHaveBeenCalledTimes(1)
    page.select('Models')
    const path = () => page.element.querySelector<HTMLInputElement>('[placeholder="/models/ggml-custom.bin"]')!
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(path(), '/draft.bin')
      path().dispatchEvent(new Event('input', { bubbles: true }))
    })
    await page.render('hidden')
    let answer!: (value: typeof models) => void
    page.catalog.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve }))
    await page.render('visible')
    expect(path().value).toBe('/draft.bin')
    const remove = () => page.element.querySelector<HTMLButtonElement>('[aria-label="Remove English"]')!
    expect(page.element.textContent).toContain('Updating…')
    expect(remove().disabled).toBe(true)
    await act(async () => answer(models))
    expect(remove().disabled).toBe(false)
    expect(path().value).toBe('/draft.bin')
  } finally {
    page.close()
  }
})

it('shows the catalog on a new visit without remembering provider choices', async () => {
  const page = mount()
  try {
    await page.render('visible')
    await page.render('closed')
    page.catalog.mockImplementationOnce(() => new Promise(() => {}))
    page.options.mockImplementationOnce(() => new Promise(() => {}))
    await page.render('visible')
    expect(page.element.querySelector('.voice-nav-count')?.textContent).toBe('1')
    expect(page.element.textContent).not.toContain('Who listens')
    page.select('Models')
    expect(page.element.querySelector<HTMLButtonElement>('[aria-label="Remove English"]')?.disabled).toBe(true)
  } finally {
    page.close()
  }
})

it('does not keep an audio file in a parked workspace', async () => {
  const page = mount()
  try {
    await page.render('visible')
    page.select('Transcribe')
    expect(page.element.querySelector('[data-unmount-when-left]')).toBeNull()
    const file = page.element.querySelector<HTMLInputElement>('input[type="file"]')!
    Object.defineProperty(file, 'files', { value: [new File(['audio'], 'sample.wav')] })
    act(() => { file.dispatchEvent(new Event('change', { bubbles: true })) })
    expect(page.element.querySelector('[data-unmount-when-left]')).not.toBeNull()
  } finally {
    page.close()
  }
})

it('unmounts setup while it asks for a provider key', async () => {
  const page = mount()
  try {
    page.options.mockResolvedValueOnce({
      ...choices,
      listening: {
        ready: false,
        chosen: 'remote',
        options: [
          {
            id: 'remote',
            name: 'Remote',
            kind: 'service',
            about: 'Speech',
            ready: false,
            needs: [{ kind: 'key', provider: 'remote', says: 'Enter a key' }],
          },
        ],
      },
    })
    await page.render('visible')
    expect(page.element.textContent).toContain('Enter a key')
    expect(page.element.querySelector('[data-unmount-when-left]')).not.toBeNull()
  } finally {
    page.close()
  }
})

function typeText(input: HTMLInputElement, text: string) {
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, text)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

it('keeps the section chosen while diagnostics were starting', async () => {
  const page = mount({ pageId: 'voice', id: 7, context: { action: 'dictate' } })
  try {
    let answer!: (value: typeof report) => void
    page.doctor.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve }))
    await page.render('visible')
    page.select('Models')
    const path = () => page.element.querySelector<HTMLInputElement>('[placeholder="/models/ggml-custom.bin"]')!
    typeText(path(), '/draft.bin')
    await act(async () => answer(report))
    expect(path().value).toBe('/draft.bin')
    expect(page.start).not.toHaveBeenCalled()
  } finally {
    page.close()
  }
})

function providers(model: string, chosen = 'one'): Choices {
  return {
    ...choices,
    reading: {
      chosen,
      ready: true,
      options: ['one', 'two'].map((id) => ({
        id, name: id, kind: 'engine', ready: true, needs: [], about: '', voices: 'type',
        model, models: [{ id: 'a', name: 'A' }, { id: 'b', name: 'B' }],
      })),
    },
  }
}

it('waits for the saved model before taking the next voice edit', async () => {
  const page = mount()
  try {
    page.options.mockResolvedValue(providers('a'))
    await page.render('visible')
    const model = () => page.element.querySelector<HTMLSelectElement>('[aria-label="one model"]')!
    const voice = () => page.element.querySelector<HTMLInputElement>('[aria-label="one voice"]')!
    const save = () => Array.from(page.element.querySelectorAll('button')).find((button) => button.textContent === 'Save')!
    act(() => {
      model().value = 'b'
      model().dispatchEvent(new Event('change', { bubbles: true }))
    })
    let answer!: (value: Choices) => void
    page.options.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve }))
    await act(async () => save().click())
    expect(model().value).toBe('b')
    expect(voice().disabled).toBe(true)
    await act(async () => answer(providers('b')))
    expect(voice().disabled).toBe(false)
    typeText(voice(), 'speaker')
    await act(async () => save().click())
    expect(page.save).toHaveBeenLastCalledWith(expect.objectContaining({ model: 'b', voice: 'speaker' }))
  } finally {
    page.close()
  }
})

it('keeps a voice draft on its provider when the active provider changes', async () => {
  const page = mount()
  try {
    page.options.mockResolvedValueOnce(providers('a'))
    await page.render('visible')
    const voice = () => page.element.querySelector<HTMLInputElement>('[aria-label="one voice"]')!
    typeText(voice(), 'speaker')
    await page.render('hidden')
    page.options.mockResolvedValueOnce(providers('a', 'two'))
    await page.render('visible')
    expect(voice().value).toBe('speaker')
  } finally {
    page.close()
  }
})

it('keeps the router voice within a provider and the selection made during a read', async () => {
  const page = mount()
  try {
    page.doctor.mockResolvedValue({ ...report, tts: { backend: 'router' } })
    let answer!: (value: Awaited<ReturnType<typeof page.config>>) => void
    page.config.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve }))
    await page.render('visible')
    await act(async () => {
      const label = Array.from(page.element.querySelectorAll('.voice-nav-label')).find((node) => node.textContent === 'Overview')
      label!.closest('button')!.click()
    })
    const select = () => page.element.querySelector<HTMLSelectElement>('[aria-label="router text to speech model"]')!
    await act(async () => {
      select().value = 'b::two'
      select().dispatchEvent(new Event('change', { bubbles: true }))
    })
    expect(page.setConfig).toHaveBeenCalledWith({
      id: 'voice', value: { tts: { router: { model: 'b::two', voice: 'custom' } } },
    })
    await act(async () => answer({ tts: { router: { model: 'a::one', voice: '' } } }))
    expect(select().value).toBe('b::two')
  } finally {
    page.close()
  }
})

it('shows installed model actions after the final file completes', async () => {
  const page = mount()
  try {
    page.catalog.mockResolvedValueOnce({ ...models, models: [{ ...models.models[0], installed: false }] })
    await page.render('visible')
    page.select('Models')
    const file = { id: 'live', file: 'weights', total_bytes: 10 }
    await act(async () => {
      page.progress({ ...file, received_bytes: 10, done: true })
      page.progress({ ...file, received_bytes: 5, done: false })
    })
    act(() => page.progress({ ...file, received_bytes: 6, done: false }))
    expect(page.element.querySelector<HTMLButtonElement>('[aria-label="Remove English"]')?.disabled).toBe(false)
  } finally {
    page.close()
  }
})

it('starts a new server address with an empty key selection', async () => {
  const page = mount()
  try {
    page.options.mockResolvedValueOnce({
      ...choices,
      listening: {
        chosen: 'address', ready: false,
        options: [{
          id: 'address', name: 'Server', kind: 'service', about: '', needs: [], ready: true,
          address: 'https://a.example/v1', types_model: true, model: 'demo',
        }],
      },
    })
    await page.render('visible')
    const key = () => page.element.querySelector<HTMLButtonElement>('.voice-key-field button')!
    act(() => key().click())
    expect(key().textContent).toBe('secret://MINE')
    typeText(page.element.querySelector<HTMLInputElement>('input[id$="-address"]')!, 'https://b.example/v1')
    expect(key().textContent).toBe('Choose')
  } finally {
    page.close()
  }
})
