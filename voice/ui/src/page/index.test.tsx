// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import type { Choices } from '../lib/choices'
import { DictationController } from '../lib/dictation'
import { VoicePage } from './index'

vi.mock('@iii-dev/console-ui', () => {
  const wrap = ({ children }: { children: ReactNode }) => <>{children}</>
  return {
    PageShell: wrap, PageBody: wrap, PageSidebar: wrap, PageMain: wrap,
    PageHeader: ({ description }: { description: ReactNode }) => <header>{description}</header>,
    ShadcnCard: wrap, ShadcnBadge: wrap, ShadcnInput: 'input', ShadcnTextarea: 'textarea',
    ShadcnButton: 'button', IconButton: () => null, ShadcnCheckbox: () => null,
    StatusDot: () => null, StatusPanel: () => null, Selector: () => null, Skeleton: () => null,
    WorkerConfigurationDialog: () => null, ConfirmDialog: () => null,
  }
})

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

function mount() {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const element = document.createElement('div')
  const root = createRoot(element)
  const observers: string[] = []
  const handlers = new Set<string>()
  const catalog = vi.fn(async () => models)
  const options = vi.fn(async () => choices)
  const host = {
    uiClasses: {}, components: {},
    iii: {
      browserId: 'tab',
      call: async (id: string) => {
        if (id === 'voice::models::list') return catalog()
        if (id === 'voice::choices::list') return options()
        if (id === 'voice::doctor') return report
        if (id === 'voice::dictation::list') return { sessions: [] }
        throw new Error(id)
      },
      on: (id: string) => {
        handlers.add(id)
        return () => handlers.delete(id)
      },
      observe: (source: string) => {
        observers.push(source)
        return () => observers.splice(observers.indexOf(source), 1)
      },
    },
  } as unknown as Host
  const controller = new DictationController(host)
  const render = async (mode: 'visible' | 'hidden' | 'closed') => {
    await act(async () => root.render(mode === 'closed' ? null : (
      <Activity mode={mode}>
        <VoicePage host={host} controller={controller} panelSide="left" tabId="test" />
      </Activity>
    )))
    expect(observers.slice().sort()).toEqual(mode === 'visible' ? ['voice::on-choice', 'voice::on-model-progress'] : [])
    expect(handlers.size).toBe(mode === 'visible' ? 4 : 0)
  }
  const select = (section: string) => act(() => {
    const label = Array.from(element.querySelectorAll('.voice-nav-label')).find((node) => node.textContent === section)
    label!.closest('button')!.click()
  })
  return { element, render, catalog, options, select, close: () => act(() => root.unmount()) }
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
