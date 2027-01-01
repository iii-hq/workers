import { Children, isValidElement, type ReactNode, type ReactElement } from 'react'
import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { VoicesSection } from '../page/VoicesSection'
import { PresetEditor } from '../page/PresetEditor'
import { ChainSettingsNote } from '../page/ChainSettingsNote'
import { useRouterSpeechModels } from './router'
import { settingsFate } from './provider-settings'
import { useSettingsChanged } from './settings-events'
import type { Preset, SpeechSettings } from './speech-settings'

// Run the section's handlers and hooks without a DOM, as in controls.test.
const hooks = vi.hoisted(() => ({ cursor: 0, slots: [] as any[], effects: [] as Array<() => void | (() => void)> }))
vi.mock('react', async (original) => ({
  ...await original<typeof import('react')>(),
  useId: () => 'editor',
  useCallback: (fn: unknown) => fn,
  useRef(initial: unknown) {
    return hooks.slots[hooks.cursor++] ??= { current: initial }
  },
  useState(initial: any) {
    const i = hooks.cursor++
    if (!(i in hooks.slots)) hooks.slots[i] = typeof initial === 'function' ? initial() : initial
    return [hooks.slots[i], (next: any) => { hooks.slots[i] = typeof next === 'function' ? next(hooks.slots[i]) : next }]
  },
  useEffect: (fn: () => void) => { hooks.effects.push(fn) },
}))
vi.mock('@iii-dev/console-ui', () => ({
  ShadcnInput: 'input', ShadcnButton: 'button', IconButton: 'button', ConfirmDialog: 'dialog', StatusPanel: 'aside',
}))
vi.mock('./router', () => ({ useRouterSpeechModels: vi.fn(() => ({ models: [], error: null })), routerModelOptions: () => [] }))
const playback = vi.hoisted(() => ({ stop: vi.fn(), phase: 'idle' }))
vi.mock('./playback', () => ({ useBrowserPlayback: () => ({
  state: { phase: playback.phase }, stop: playback.stop, play: (synthesize: () => Promise<unknown>) => synthesize(),
}) }))

function elements(node: ReactNode): ReactElement<any>[] {
  return Children.toArray(node).flatMap((child) =>
    isValidElement<{ children?: ReactNode; actions?: ReactNode }>(child)
      ? [child, ...elements(child.props.children), ...elements(child.props.actions)] : [])
}
const events = { addEventListener: vi.fn(), removeEventListener: vi.fn() }
beforeEach(() => {
  hooks.cursor = 0
  hooks.slots = []
  playback.stop.mockClear()
  playback.phase = 'idle'
  hooks.effects = []
  vi.stubGlobal('window', { ...events, setInterval: vi.fn(), clearInterval: vi.fn() })
  vi.stubGlobal('document', { ...events, visibilityState: 'visible' })
})
afterEach(() => { vi.unstubAllGlobals() })

it('accepts an unlisted ID alongside provider suggestions', () => {
  const view = () => {
    hooks.cursor = 0
    return elements(PresetEditor({
      id: 'reader', preset: { chain: [{ model: 'demo::model' }] },
      busy: false, notice: null, takenIds: [], models: [], onSave: vi.fn(), onCancel: vi.fn(),
      voices: { voices: [{ provider: 'demo', model: 'model', id: 'listed', name: 'Listed' }] },
    }))
  }
  const input = () => view().find(({ props }) => props['aria-label'] === 'Voice for voice 1')!
  expect(view().some(({ type, props }) => type === 'option' && props.value === 'listed')).toBe(true)
  input().props.onChange({ target: { value: 'not-listed' } })
  expect(input().props.value).toBe('not-listed')
})

it('passes manual refreshes to the model catalog too', () => {
  const host = { iii: {} } as Host
  VoicesSection({ host, onNotice: vi.fn(), refreshSignal: 4 })
  expect(useRouterSpeechModels).toHaveBeenLastCalledWith(host.iii, 'tts', true, 4)
})

it('locks the entire pending preset draft, including provider choices', () => {
  const editor = PresetEditor({
    id: null, preset: { chain: [{ model: 'a' }, { model: 'b' }], tags: { tag: 'hi', placement: 'sentence' } },
    busy: true, notice: null, takenIds: [], models: [], voices: { voices: [] }, onSave: vi.fn(), onCancel: vi.fn(),
  })
  const controls = elements(editor)
  const note = controls.find((item) => item.type === ChainSettingsNote)!
  const choices = elements(ChainSettingsNote({ ...note.props, fate: 'unresolved' }))
  const inputs = [...controls, ...choices].filter(({ props }) => props.onChange || props.onClick)
  expect(inputs.length).toBeGreaterThan(15)
  for (const { props } of inputs) expect(props.disabled).toBe(true)
})

it('refreshes on the browser reconnecting to the engine and removes the listener on unmount', () => {
  const reload = vi.fn()
  const off = vi.fn()
  const connect = vi.fn((fn: (state: unknown) => void) => {
    fn('connected')
    return off
  })
  useSettingsChanged({ iii: { on: () => vi.fn(), observe: () => vi.fn(), addConnectionStateListener: connect } } as unknown as Host, reload)
  const dispose = hooks.effects[0]()
  expect(window.setInterval).not.toHaveBeenCalled()
  const change = connect.mock.calls[0][0]
  change('disconnected')
  expect(reload).not.toHaveBeenCalled()
  change('connected')
  expect(reload).toHaveBeenCalledOnce()
  dispose?.()
  expect(off).toHaveBeenCalledOnce()
})

it('offers manual refresh if subscribing to changes fails', async () => {
  const call = vi.fn().mockResolvedValue({ version: 1, speed: 1, presets: {}, languages: {}, modes: [], cleanup: {} })
  const host = { iii: {
    call, on: () => vi.fn(), observe: () => { throw new Error('offline') }, addConnectionStateListener: () => vi.fn(),
  } } as unknown as Host
  const view = () => {
    hooks.cursor = 0
    return elements(VoicesSection({ host, onNotice: vi.fn(), refreshSignal: 0 }))
  }
  view()
  hooks.effects[0]()
  hooks.effects[2]()
  await Promise.resolve()
  expect(view().some(({ props }) => props.headline === 'Live updates unavailable' && props.detail.includes('Refresh'))).toBe(true)
})

function section(preset: Preset = { chain: [{ model: 'demo::model' }] }, languages: SpeechSettings['languages'] = {}) {
  const settings = { worker_instance: 'boot', version: 3, speed: 1, presets: { a: preset }, languages, modes: [], cleanup: {} }
  const call = vi.fn().mockResolvedValueOnce(settings)
  const connect = vi.fn((_change: (state: string) => void) => vi.fn())
  const host = { iii: {
    call, on: () => vi.fn(), observe: () => vi.fn(), addConnectionStateListener: connect,
  } } as unknown as Host
  const view = () => {
    hooks.cursor = 0
    return elements(VoicesSection({ host, onNotice: vi.fn(), refreshSignal: 0 }))
  }
  view()
  // Only run the mount read. Router and event hooks have separate tests.
  hooks.effects[0]()
  return { view, call, settings, connect }
}

it('keeps a draft but blocks Save after a reconnect finds a new instance at the same version', async () => {
  const { view, call, settings, connect } = section()
  hooks.effects[2]()
  await Promise.resolve()
  const open = () => view().find(({ props }) => props['aria-label'] === 'Edit a')!.props.onClick()
  const editor = () => view().find((item) => item.type === PresetEditor)!.props
  const form = () => elements(PresetEditor(editor()))
  const name = () => form().find(({ props }) => props['aria-label'] === 'Preset name')!.props
  const save = () => form().find(({ props }) => props.children === 'Save preset')!.props
  open()
  name().onChange({ target: { value: 'My draft' } })
  expect(save().disabled).toBe(false)

  const restored = { ...settings, worker_instance: 'new' }
  call.mockResolvedValueOnce(restored)
  connect.mock.calls[0][0]('connected')
  await Promise.resolve()
  expect(save().disabled).toBe(true)
  expect(name().value).toBe('My draft')
  expect(editor().notice).toContain('Refresh')
  editor().onCancel()
  open()
  expect(save().disabled).toBe(true)

  call.mockResolvedValueOnce(restored)
  hooks.effects[0]()
  await Promise.resolve()
  expect(save().disabled).toBe(true)
  editor().onCancel()
  open()
  expect(save().disabled).toBe(false)
})

it('treats a failed catalog lookup as unknown when carrying provider settings forward', async () => {
  const { view } = section()
  await Promise.resolve()
  view().find(({ props }) => props['aria-label'] === 'Edit a')!.props.onClick()
  vi.mocked(useRouterSpeechModels).mockReturnValueOnce({ models: [], error: 'offline' })
  const editor = view()
  expect(editor.some(({ props }) => props.headline === 'Could not load speech models' && props.detail.includes('Refresh'))).toBe(true)
  const { models } = editor.find((item) => item.type === PresetEditor)!.props
  const original = { model: 'odd::id', settings: { stability: 0.5 } }
  expect(settingsFate({ ...original, model: 'local::m' }, original, models)).toBe('unresolved')
})

it('asks storage for changes and previews the displayed revision', async () => {
  const { view, call } = section()
  await Promise.resolve()
  expect(call).toHaveBeenCalledWith('voice::settings::get', { refresh: true, with_instance: true })
  call.mockResolvedValueOnce({ model: 'a' })
  const controls = view()
  const hint = controls.find(({ props }) => props.label === 'Preview text')!.props.hint
  expect(hint).toContain('providers')
  expect(hint).toContain('charge')
  controls.find(({ props }) => props['aria-label'] === 'Preview a')!.props.onClick()
  expect(call).toHaveBeenLastCalledWith('voice::speak', expect.objectContaining({
    preset: 'a', if_speech_version: 3, if_instance: 'boot', max_attempts: 1, require_provider: true,
  }), { timeoutMs: 130_000 })
})

it.each(['speaking', 'loading'])('stops a removed preset while its preview is %s', async (phase) => {
  const { view, call, settings } = section()
  await Promise.resolve()
  const button = (label: string) => view().find(({ props }) => props['aria-label'] === label)!.props
  call.mockResolvedValueOnce({ model: 'reader' })
  button('Preview a').onClick()
  playback.phase = phase
  expect(button('Stop a')).toBeDefined()
  button('Remove a').onClick()
  const dialog = view().find(({ props }) => props.open && props.confirmLabel === 'Remove')!
  expect(playback.stop).not.toHaveBeenCalled()
  call.mockResolvedValueOnce({ removed: true, version: 4 }).mockResolvedValueOnce({ ...settings, version: 4, presets: {} })
  await dialog.props.onConfirm()
  expect(playback.stop).toHaveBeenCalledOnce()
  expect(view().some(({ props }) => props['aria-label'] === 'Stop a')).toBe(false)
})

it('keeps another preview started while removal is pending', async () => {
  const { view, call, settings } = section()
  const presets = { b: settings.presets.a }
  Object.assign(settings.presets, presets)
  await Promise.resolve()
  const click = (label: string) => view().find(({ props }) => props['aria-label'] === label)!.props.onClick()
  call.mockResolvedValueOnce({ model: 'reader' })
  click('Preview a')
  playback.phase = 'speaking'
  click('Remove a')
  call.mockResolvedValueOnce({ removed: true, version: 4 }).mockResolvedValueOnce({ model: 'other' })
    .mockResolvedValueOnce({ ...settings, version: 4, presets })
  const removing = view().find(({ props }) => props.open && props.confirmLabel === 'Remove')!.props.onConfirm()
  click('Preview b')
  await removing
  expect(playback.stop).not.toHaveBeenCalled()
  expect(view().some(({ props }) => props['aria-label'] === 'Stop b')).toBe(true)
})

it('keeps the preview when removal fails and the preset remains', async () => {
  const { view, call, settings } = section()
  await Promise.resolve()
  call.mockResolvedValueOnce({ model: 'reader' })
  view().find(({ props }) => props['aria-label'] === 'Preview a')!.props.onClick()
  playback.phase = 'speaking'
  view().find(({ props }) => props['aria-label'] === 'Remove a')!.props.onClick()
  call.mockRejectedValueOnce(new Error('in use')).mockResolvedValueOnce(settings)
  const dialog = view().find(({ props }) => props.open && props.confirmLabel === 'Remove')!
  await expect(dialog.props.onConfirm()).rejects.toThrow('in use')
  expect(playback.stop).not.toHaveBeenCalled()
})

it('stops the preview when a refresh drops its preset', async () => {
  const { view, call, settings } = section()
  await Promise.resolve()
  call.mockResolvedValueOnce({ model: 'reader' })
  view().find(({ props }) => props['aria-label'] === 'Preview a')!.props.onClick()
  playback.phase = 'speaking'
  call.mockResolvedValueOnce({ ...settings, version: 4, presets: {} })
  hooks.effects[0]()
  await vi.waitFor(() => expect(playback.stop).toHaveBeenCalledOnce())
})

it('previews in the preset’s language until a text is typed, and again once it is cleared', async () => {
  const { view, call } = section(undefined, { de: { speak: 'a' } })
  await Promise.resolve()
  const field = () => view().find(({ props }) => props['aria-label'] === 'Preview text')!.props
  const heard = () => {
    call.mockResolvedValueOnce({ model: 'a' })
    const button = view().find(({ props }) => props['aria-label'] === 'Preview a')!.props
    expect(button.disabled).toBe(false)
    button.onClick()
    return call.mock.lastCall![1].text
  }
  expect(field().value).toBe('')
  expect(heard()).toBe('Hallo! So lese ich dir die Antworten vor.')
  field().onChange({ target: { value: 'My own words' } })
  expect(heard()).toBe('My own words')
  field().onChange({ target: { value: '  ' } })
  expect(heard()).toBe('Hallo! So lese ich dir die Antworten vor.')
})

it('previews an unassigned preset in the one language the router lists for its voice', async () => {
  const { view, call } = section({ chain: [{ model: 'demo::model', voice: 'thorsten' }] })
  await Promise.resolve()
  call.mockResolvedValueOnce([{ provider: 'demo', model: 'model', id: 'thorsten', name: 'Thorsten', languages: ['de-DE'] }])
  hooks.effects[1]()
  await vi.waitFor(() => expect(hooks.slots).toContainEqual({ voices: [expect.objectContaining({ id: 'thorsten' })] }))
  call.mockResolvedValueOnce({ model: 'a' })
  view().find(({ props }) => props['aria-label'] === 'Preview a')!.props.onClick()
  expect(call.mock.lastCall![1].text).toBe('Hallo! So lese ich dir die Antworten vor.')
})

it.each([
  [{ model: 'bare' }],
  [{ model: 'demo::first' }, { model: 'bare' }],
  [{ model: 'demo::first' }, { model: 'demo::' }],
  [{ model: 'device', where: 'device' as const }],
].map((chain) => ({ chain })))('blocks an unbound or device-only preview ($chain)', async ({ chain }) => {
  const { view, call } = section({ chain })
  await Promise.resolve()
  const controls = view()
  const button = controls.find(({ props }) => props['aria-label'] === 'Preview a')!.props
  expect(button.disabled).toBe(true)
  expect(controls.some(({ props }) => props.id === button['aria-describedby'] && props.children?.includes?.('Preview needs'))).toBe(true)
  button.onClick()
  expect(call).toHaveBeenCalledTimes(1)
})

it('checks only reachable worker attempts before a strict preview', async () => {
  const { view, call } = section({ fallback: 'fail', chain: [
    { model: 'device', where: 'device' }, { model: 'demo::first' }, { model: 'bare' },
  ] })
  await Promise.resolve()
  call.mockResolvedValueOnce({ model: 'first' })
  const button = view().find(({ props }) => props['aria-label'] === 'Preview a')!.props
  expect(button.disabled).toBe(false)
  button.onClick()
  expect(call).toHaveBeenLastCalledWith('voice::speak', expect.objectContaining({
    require_provider: true, max_attempts: 1,
  }), { timeoutMs: 130_000 })
})

it.each([false, true])('synchronizes the speed after saving (further edit %s)', async (edit) => {
  const { view, call, settings } = section()
  await Promise.resolve()
  const speed = () => view().find(({ props }) => props['aria-label'] === 'Default speed')!.props
  speed().onChange({ target: { value: '1.5' } })
  call.mockResolvedValueOnce({ version: 4 }).mockResolvedValueOnce({ ...settings, version: 5, speed: 2 })
  view().find((item) => item.type === 'form' && elements(item).some(({ props }) =>
    props['aria-label'] === 'Default speed'))!.props.onSubmit({ preventDefault: vi.fn() })
  if (edit) speed().onChange({ target: { value: '1.75' } })
  await vi.waitFor(() => expect(call).toHaveBeenCalledTimes(3))
  expect(speed().value).toBe(edit ? '1.75' : '2')
})

it('keeps a second language typed during the first save', async () => {
  const { view, call, settings } = section()
  await Promise.resolve()
  const language = () => view().find(({ props }) => props['aria-label'] === 'Language tag')!.props
  language().onChange({ target: { value: 'de' } })
  call.mockResolvedValueOnce({ version: 4 }).mockResolvedValueOnce({ ...settings, version: 4, languages: { de: {} } })
  view().find((item) => item.type === 'form' && elements(item).some(({ props }) =>
    props['aria-label'] === 'Language tag'))!.props.onSubmit({ preventDefault: vi.fn() })
  language().onChange({ target: { value: 'fr' } })
  await vi.waitFor(() => expect(call).toHaveBeenCalledTimes(3))
  expect(language().value).toBe('fr')
})
