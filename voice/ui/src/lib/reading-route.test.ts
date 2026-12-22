import { describe, expect, it } from 'vitest'
import { blockedDetail, readingRoute, routeSummary } from './reading-route'
import type { DoctorResponse } from './types'

type Tts = DoctorResponse['tts']

const tts = (over: Partial<Tts>): Tts => ({ backend: 'piper', available: true, playing: 0, ...over })
const presets = (available: boolean, problem?: string) => ({ languages: 2, available, problem })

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

  it('blocks when neither path can read and says why for both', () => {
    const report = tts({ available: false, problem: 'piper missing', presets: presets(false, 'router down') })
    expect(readingRoute(report)).toMatchObject({ state: 'blocked', canSpeak: false })
    expect(blockedDetail(report)).toBe('piper missing Presets: router down')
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
