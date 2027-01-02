import { afterEach, describe, expect, it, vi } from 'vitest'
import type { ExtensionIii } from '@iii-dev/console-ui'
import { type JsonObject, dictionarySetting, folderLines, patchConfig, readConfig, setPath } from './config'

describe('voice configuration identity', () => {
  afterEach(() => vi.unstubAllGlobals())

  it('reads the entry owned by the addressed voice worker', async () => {
    const call = vi.fn(async (fn: string) => fn === 'voice::configuration-id'
      ? { id: 'project-voice-hash' } : { value: { stt: { backend: 'router' } } })
    expect(await readConfig({ call } as unknown as ExtensionIii)).toEqual({ stt: { backend: 'router' } })
    expect(call).toHaveBeenCalledWith('configuration::get', { id: 'project-voice-hash' })
  })

  it('patches one resolved entry and preserves raw environment references', async () => {
    const call = vi.fn(async (fn: string) => {
      if (fn === 'voice::configuration-id') return { id: 'custom-voice' }
      if (fn === 'configuration::get') return { value: { token: '${API_TOKEN}' } }
      return {}
    })
    await patchConfig({ call } as unknown as ExtensionIii, (value) => ({ ...value, max_sessions: 4 }))
    expect(call.mock.calls.filter(([fn]) => fn === 'voice::configuration-id')).toHaveLength(1)
    expect(call).toHaveBeenCalledWith('configuration::get', { id: 'custom-voice', raw: true })
    expect(call).toHaveBeenCalledWith('configuration::set', { id: 'custom-voice', value: { token: '${API_TOKEN}', max_sessions: 4 } })
  })

  it('never writes a legacy global entry if identity discovery fails', async () => {
    const call = vi.fn().mockRejectedValue(new Error('worker disconnected'))
    await expect(patchConfig({ call } as unknown as ExtensionIii, () => ({}))).rejects.toThrow('worker disconnected')
    expect(call).toHaveBeenCalledTimes(1)
  })

  it.each([false, true])('queues model edits without Web Locks when the first write fails: %s', async (firstFails) => {
    vi.stubGlobal('navigator', {})
    const initial = { models_dir: '${VOICE_MODELS_DIR}' }
    let stored: JsonObject = initial
    let writes = 0
    const call = vi.fn(async (fn: string, payload: { value?: JsonObject }) => {
      if (fn === 'voice::configuration-id') return { id: 'custom-voice' }
      if (fn === 'configuration::get') return { value: stored }
      const first = ++writes === 1
      // Keep the first write in flight while the second action starts.
      if (first) await new Promise<void>((resolve) => setTimeout(resolve, 0))
      if (first && firstFails) throw new Error('write failed')
      stored = payload.value!
      return {}
    })
    const iii = { call } as unknown as ExtensionIii
    const first = patchConfig(iii, (value) => setPath(value, ['stt', 'whisper_cpp', 'custom_models'], ['/models/custom.bin']))
    const second = patchConfig(iii, (value) => setPath(value, ['stt', 'whisper_cpp', 'model'], 'whisper-base'))
    const [result] = await Promise.allSettled([first, second])
    expect(result.status).toBe(firstFails ? 'rejected' : 'fulfilled')
    expect(await second).toEqual({ ...initial, stt: { whisper_cpp: firstFails
      ? { model: 'whisper-base' }
      : { model: 'whisper-base', custom_models: ['/models/custom.bin'] } } })
    expect(stored).toEqual(await second)
  })
})

describe('booleanAt', () => {
  it('reads a boolean and falls back for anything else', async () => {
    const { booleanAt } = await import('./config')
    expect(booleanAt({ tts: { chat_controls: true } }, ['tts', 'chat_controls'], false)).toBe(true)
    expect(booleanAt({ tts: { chat_controls: 'yes' } }, ['tts', 'chat_controls'], false)).toBe(false)
    expect(booleanAt(undefined, ['stt', 'cleanup', 'enabled'], true)).toBe(true)
  })
})

it('only saves a plain dictionary worker name and removes the setting when cleared', () => {
  expect(dictionarySetting('  MyWords ')).toEqual({ worker: 'MyWords' })
  expect(dictionarySetting('   ')).toBeUndefined()
  for (const name of ['two words', 'words::list', 'iii-cli:123', 'bad\u0000name']) {
    expect(dictionarySetting(name)).toBeNull()
  }
})

it('keeps folder paths intact and omits a cleared exclusion list', () => {
  expect(folderLines(' /sky map/ \n\n /cloud,bank\n')).toEqual(['/sky map/', '/cloud,bank'])
  expect(folderLines('  \n ')).toBeUndefined()
  expect(folderLines('/sky\nrelative')).toEqual(['/sky', 'relative'])
})
