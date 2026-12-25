import { describe, expect, it, vi } from 'vitest'
import type { ExtensionIii } from '@iii-dev/console-ui'
import { speakFromReport } from './client'
import { blockedDetail, readingRoute, routeSummary } from './reading-route'
import type { DoctorResponse } from './types'

type Tts = DoctorResponse['tts']

const tts = (over: Partial<Tts>): Tts => ({ backend: 'piper', available: true, playing: 0, ...over })
const presets = (available: boolean, problem?: string) => ({ languages: 2, renderable_languages: 2, max_attempts: 2, available, problem })

describe('readingRoute', () => {
  it('reads only the engine on a worker without presets, old or new', () => {
    expect(readingRoute(tts({}))).toMatchObject({ state: 'ready', canSpeak: true, presetLanguages: 0 })
    expect(readingRoute(tts({ available: false }))).toMatchObject({ state: 'blocked', canSpeak: false })
    expect(routeSummary(readingRoute(tts({})), tts({}), 'Piper')).toBeNull()
  })

  it('lets a request go when the engine is down but a preset can render', () => {
    const report = tts({ available: false, problem: 'piper missing', presets: presets(true) })
    expect(readingRoute(report)).toMatchObject({ state: 'partial', canSpeak: true, presetsReady: true })
    expect(blockedDetail(report)).toBeNull()
    expect(routeSummary(readingRoute(report), report, 'Piper')).toContain('Piper is not ready')
  })

  it('names the provider path for a local engine, upfront', () => {
    const report = tts({ backend: 'host', presets: presets(true) })
    const summary = routeSummary(readingRoute(report), report, 'System voice')
    expect(summary).toContain('leaves the worker for a speech provider through llm-router')
    expect(summary).toContain('System voice reads text when no preset matches')
  })

  it('flags presets that cannot read even when the engine can, since they do not fall back to it', () => {
    const report = tts({ presets: presets(false, 'llm-router lists no text-to-speech models') })
    expect(readingRoute(report)).toMatchObject({ state: 'partial', canSpeak: true, presetsReady: false })
    expect(routeSummary(readingRoute(report), report, 'Piper')).toMatch(/no text-to-speech models.*does not stand in/)
  })

  it('lets a configured worker route try a provider even when the catalog is empty', () => {
    const report = tts({ available: false, problem: 'piper missing',
      presets: presets(false, 'llm-router lists no text-to-speech models') })
    const route = readingRoute(report)
    expect(route).toMatchObject({ state: 'partial', canSpeak: true, presetsReady: false })
    expect(routeSummary(route, report, 'Piper')).toMatch(/provider.*unverified.*no text-to-speech models/)
    expect(blockedDetail(report)).toBeNull()
  })

  it('blocks when neither path can read and says why for both', () => {
    const report = tts({ available: false, problem: 'piper missing',
      presets: { ...presets(false, 'device only'), renderable_languages: 0, max_attempts: 0 } })
    expect(readingRoute(report)).toMatchObject({ state: 'blocked', canSpeak: false })
    expect(blockedDetail(report)).toBe('piper missing Presets: device only')
  })

  it('always blocks when off, ready presets or not', () => {
    const report = tts({ backend: 'off', available: false, presets: presets(true) })
    expect(readingRoute(report)).toMatchObject({ state: 'off', canSpeak: false, presetsReady: false })
    expect(routeSummary(readingRoute(report), report, 'Off')).toBeNull()
    expect(blockedDetail(report)).toContain('Off blocks presets too')
  })

  it('follows the report it is given, with nothing kept from an earlier one', () => {
    const before = tts({ available: false, presets: presets(true) })
    const after = tts({ backend: 'off', available: false, presets: presets(true) })
    expect(readingRoute(before).canSpeak).toBe(true)
    expect(readingRoute(after).canSpeak).toBe(false)
    expect(readingRoute(before).canSpeak).toBe(true)
  })
})

describe('automatic reading routes', () => {
  it('allows playback but warns when some languages only have device voices', () => {
    const report = tts({ presets: { ...presets(true), renderable_languages: 1 } })
    const route = readingRoute(report)
    expect(route).toMatchObject({ state: 'partial', canSpeak: true })
    expect(routeSummary(route, report, 'Piper')).toContain('device-only')
    expect(readingRoute(tts({ presets: presets(true) })).state).toBe('ready')
  })

  it('keeps text local if the displayed report only showed a local engine', async () => {
    const call = vi.fn()
    await speakFromReport({ call } as unknown as ExtensionIii, { text: 'Example' },
      { tts: tts({}), speech_version: 0 })
    expect(call).toHaveBeenCalledWith('voice::speak',
      { text: 'Example', if_speech_version: 0, local_only: true, max_attempts: 1 },
      { timeoutMs: 130_000 })
  })

  it('rejects a chain beyond the browser timer range before submitting text', async () => {
    const call = vi.fn()
    const report = tts({ presets: { ...presets(true), max_attempts: 18_000 } })
    await expect(speakFromReport({ call } as unknown as ExtensionIii, { text: 'Example' },
      { tts: report })).rejects.toThrow('Too many speech attempts')
    expect(call).not.toHaveBeenCalled()
  })

  it('allows a whole fallback chain and binds playback to the reported revision', async () => {
    const call = vi.fn()
    await speakFromReport({ call } as unknown as ExtensionIii, { text: 'Example' },
      { tts: tts({ presets: presets(true) }), speech_version: 7, worker_instance: 'boot', tts_revision: 2 })
    expect(call).toHaveBeenCalledWith('voice::speak',
      { text: 'Example', if_speech_version: 7, if_instance: 'boot', if_tts_revision: 2, local_only: false, max_attempts: 2 },
      { timeoutMs: 250_000 })
  })
})
