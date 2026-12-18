import { describe, expect, it } from 'vitest'
import { voiceIsSetUp, voiceSetupConfig, voiceSetupPlan, voiceSetupTranscriptionOptions } from './setup'
import type { DoctorResponse, ModelInfo } from './types'

const whisper: ModelInfo = {
  id: 'whisper-base', name: 'Whisper base', kind: 'whisper_ggml',
  languages: ['multilingual'], size_bytes: 147_951_465, installed: false,
}
const detector = { ...whisper, id: 'whisper-tiny', name: 'Whisper tiny', installed: true }
const turbo = { ...whisper, id: 'whisper-large-v3-turbo', name: 'Whisper large v3 turbo' }
const live: ModelInfo = { ...whisper, id: 'zipformer-en-20m', kind: 'streaming_transducer', languages: ['en'] }
const parakeet: ModelInfo = { ...live, id: 'parakeet-tdt-0.6b-v2', name: 'Parakeet TDT 0.6B v2', kind: 'offline_nemo_transducer' }
const brazilian: ModelInfo = { ...whisper, id: 'piper-br', kind: 'piper_onnx', languages: ['pt-BR'] }
const european: ModelInfo = { ...brazilian, id: 'piper-pt', languages: ['pt-PT'], installed: false }
const english: ModelInfo = { ...brazilian, id: 'piper-en', languages: ['en-US'] }
const catalog = [detector, whisper, live, european, brazilian, english, turbo, parakeet]
const portuguese = { language: 'pt', model: detector.id, piper_available: true }

describe('automatic Voice setup', () => {
  it('recommends Whisper base even when only the language detector is installed', () => {
    expect(voiceSetupPlan(portuguese, catalog, live.id, ['pt-BR']).transcription).toEqual(whisper)
  })

  it('lists the recommended option first and includes only available transcription alternatives', () => {
    expect(voiceSetupTranscriptionOptions(catalog, 'pt').map(({ model }) => model.id))
      .toEqual([whisper.id, detector.id, turbo.id])
    expect(voiceSetupTranscriptionOptions([detector, whisper, live], 'pt').map(({ model }) => model.id))
      .toEqual([whisper.id, detector.id])
  })

  it('suggests multilingual models for Chinese without including English-only models', () => {
    expect(voiceSetupTranscriptionOptions(catalog, 'zh').map(({ model }) => model.id))
      .toEqual([whisper.id, detector.id, turbo.id])
  })

  it('recommends Parakeet v3 and includes Orukeet for Portuguese', () => {
    const v3 = { ...parakeet, id: 'parakeet-tdt-0.6b-v3', languages: ['en', 'pt'] }
    const orukeet = { ...v3, id: 'orukeet' }
    const options = voiceSetupTranscriptionOptions([...catalog, v3, orukeet], 'pt')
    expect(options.slice(0, 2).map(({ model }) => model.id)).toEqual([v3.id, orukeet.id])
    expect(options[0].description).toBe('Recommended')
  })

  it('recommends Parakeet v2 for English and selects its embedded recognizer', () => {
    const plan = voiceSetupPlan({ ...portuguese, language: 'en' }, catalog, live.id, ['en-US'])
    expect(plan.transcription).toEqual(parakeet)
    expect(voiceSetupConfig({ stt: { backend: 'openai' } }, plan).stt)
      .toEqual({ backend: 'local', model: live.id, final_model: parakeet.id })
  })

  it('applies the selected alternative without changing the companion models', () => {
    const plan = voiceSetupPlan(portuguese, catalog, live.id, ['pt-BR'])
    expect(voiceSetupConfig({}, { ...plan, transcription: turbo })).toMatchObject({
      stt: { backend: 'whisper_cpp', model: live.id, whisper_cpp: { model: turbo.id } },
      tts: { backend: 'piper', piper: { model: brazilian.id } },
    })
  })

  it('selects a voice from the spoken language and uses the browser locale only for its region', () => {
    expect(voiceSetupPlan(portuguese, catalog, live.id, ['en-US', 'pt-PT']).piper?.id).toBe(european.id)
    expect(voiceSetupPlan(portuguese, catalog, live.id, ['en-US']).piper?.id).toBe(brazilian.id)
  })

  it('preserves an existing read-aloud backend when no matching Piper voice can run', () => {
    const tts = { backend: 'host' }
    for (const detection of [{ ...portuguese, piper_available: false }, { ...portuguese, language: 'cy' }]) {
      const plan = voiceSetupPlan(detection, catalog, live.id, ['en-US'])
      expect(voiceSetupConfig({ tts }, plan).tts).toEqual(tts)
    }
  })

  it('activates both downloaded models, keeping unrelated settings and the compute device', () => {
    const plan = voiceSetupPlan(portuguese, catalog, live.id, ['pt-BR'])
    const current = {
      models_dir: 'custom',
      stt: { backend: 'openai', openai: { model: 'parakeet' }, whisper_cpp: { device: 'cpu', command: '/bin/whisper-cli' } },
      tts: { backend: 'host', piper: { command: '/bin/piper' } },
    }
    expect(voiceSetupConfig(current, plan)).toEqual({
      models_dir: 'custom',
      setup_completed: true,
      stt: {
        backend: 'whisper_cpp', model: live.id, openai: current.stt.openai,
        whisper_cpp: { device: 'cpu', command: '', model: whisper.id, language: 'auto' },
      },
      tts: { backend: 'piper', piper: { command: '/bin/piper', model: brazilian.id } },
    })
  })
})

describe('Voice setup state', () => {
  const stt = {
    backend: 'local', model: live.id, installed: true, loaded: false, live_model: live.id,
    live_installed: true, live_loaded: false, models_dir: '/models', final_model: parakeet.id,
    final_state: 'installed',
  } as DoctorResponse['stt']

  it('counts models chosen by hand as set up', () => {
    expect(voiceIsSetUp({ stt })).toBe(true)
    expect(voiceIsSetUp({ stt: { ...stt, final_state: 'loaded' } })).toBe(true)
    expect(voiceIsSetUp({ stt: { ...stt, backend: 'whisper_cpp', final_state: 'off' } })).toBe(true)
    expect(voiceIsSetUp({ stt: { ...stt, backend: 'openai' } })).toBe(true)
    expect(voiceIsSetUp({ stt: { ...stt, final_model: '', final_state: 'off' } })).toBe(true)
  })

  it('sends a fresh install to setup', () => {
    expect(voiceIsSetUp({ stt: { ...stt, final_state: 'missing' } })).toBe(false)
    expect(voiceIsSetUp({ stt: { ...stt, live_installed: false } })).toBe(false)
    expect(voiceIsSetUp({ stt: { ...stt, backend: 'whisper_cpp', installed: false } })).toBe(false)
    expect(voiceIsSetUp({ stt: { ...stt, final_state: 'downloading' } })).toBe(false)
    expect(voiceIsSetUp({ stt: { ...stt, final_state: 'unknown' } })).toBe(false)
    // A remote final pass still dictates through the local live model.
    expect(voiceIsSetUp({ stt: { ...stt, backend: 'openai', live_installed: false } })).toBe(false)
  })

  it('trusts the saved flag', () => {
    expect(voiceIsSetUp({ setup_completed: true, stt: { ...stt, live_installed: false } })).toBe(true)
  })

  it('keeps a read-aloud provider instead of offering Piper', () => {
    const plan = voiceSetupPlan(portuguese, catalog, live.id, ['pt-BR'], 'openai')
    expect(plan.piper).toBeUndefined()
    expect(plan.keepsReadAloud).toBe(true)
    const tts = { backend: 'openai', openai: { voice: 'alloy' } }
    expect(voiceSetupConfig({ tts }, plan).tts).toEqual(tts)
  })

  it('keeps a configured read-aloud backend even when handed a Piper plan', () => {
    const plan = voiceSetupPlan(portuguese, catalog, live.id, ['pt-BR'])
    expect(plan.piper?.id).toBe(brazilian.id)
    for (const backend of ['router', 'off']) {
      expect(voiceSetupConfig({ tts: { backend } }, plan).tts).toEqual({ backend })
    }
  })
})
