import { describe, expect, it, vi } from 'vitest'
import {
  addWorker,
  type Choice,
  downloadSize,
  draftOf,
  isChanged,
  keepKey,
  keyOf,
  liveSourcesOf,
  megabytes,
  otherVoice,
  problemMessage,
  setRequest,
  takes,
  type SideChoices,
  voiceGroups,
  withProgress,
} from './choices'
import type { ExtensionIii } from './types'

const live = {
  id: 'engine:live', name: 'On this engine', says: 'Shows English words as you speak.', ready: false, download_bytes: 44,
}
const charged = { id: 'service:demo', name: 'Demo', says: 'Shows your words.', ready: true, charges: 'Demo charges for the sound.' }
const service: Choice = {
  id: 'service:demo', kind: 'service', name: 'Demo', about: 'Writes each sentence.', ready: true, needs: [],
  live_from: ['engine:live', 'service:demo'], model: 'demo-1',
}
const accurate: Choice = {
  id: 'engine:accurate', kind: 'engine', name: 'Accurate', about: 'With punctuation.', ready: false, live_from: ['engine:live'],
  needs: [{ kind: 'download', size_bytes: 600, parts: [], says: 'Downloads 600 bytes.' }],
}
const light: Choice = {
  ...accurate, id: 'engine:live', name: 'Light', needs: [{ kind: 'download', size_bytes: 44, parts: [], says: '' }],
}
const side: SideChoices = {
  chosen: 'service:demo', ready: true, options: [service, accurate, light],
  live_words: { on: false, sources: [live, charged] },
}

describe('the choice of who listens and who reads', () => {
  it('counts the live words in the size the person says yes to, once', () => {
    expect(downloadSize(accurate, live)).toBe(644)
    expect(downloadSize(accurate, undefined)).toBe(600)
    expect(downloadSize(accurate, { ...live, ready: true })).toBe(600)
    expect(downloadSize(light, live)).toBe(44)
    expect(downloadSize(service, undefined)).toBe(0)
  })

  it('asks for the size of the voice that was picked, with its program', () => {
    const piper: Choice = {
      ...accurate, id: 'engine:piper', name: 'Piper', live_from: undefined, voice: { id: 'amy', name: 'Amy' }, voices: 'list',
      needs: [{ kind: 'download', size_bytes: 90, parts: [], says: '' }],
    }
    const faber = { id: 'faber', name: 'Faber', installed: false, size_bytes: 63, download_bytes: 89 }
    const here = { id: 'cadu', name: 'Cadu', installed: true, size_bytes: 63 }
    const size = (id: string, picked?: typeof faber | typeof here) =>
      downloadSize(piper, undefined, otherVoice(piper, { live: '', voice: id }, picked))
    expect(size('amy')).toBe(90)
    expect(size('faber', faber)).toBe(89)
    expect(size('cadu', here)).toBe(0)
    // Back to its own, whatever was picked before.
    expect(size('amy', faber)).toBe(90)
    // A voice of a service has no files.
    expect(otherVoice(service, { live: '', voice: 'milo' }, { id: 'milo', name: 'Milo' })).toBeUndefined()
    expect(voiceGroups([faber, { ...here, needs_program: 'Install it.' }], 'Piper')[0].options.map((it) => it.description))
      .toEqual(['Download 1 MB', 'Needs a program'])
  })

  it('offers the sources of an option, and no other', () => {
    expect(liveSourcesOf(side, service).map((source) => source.id)).toEqual(['engine:live', 'service:demo'])
    expect(liveSourcesOf(side, accurate).map((source) => source.id)).toEqual(['engine:live'])
    expect(liveSourcesOf(side, { ...service, live_from: undefined })).toEqual([])
    expect(liveSourcesOf(side, { ...service, live_from: ['service:gone'] })).toEqual([])
  })

  it('never turns on a source that charges by itself', () => {
    expect(draftOf({ ...side, chosen: null }, service).live).toBe('')
    expect(draftOf(side, { ...accurate, live_from: ['service:demo'] }).live).toBe('')
    const on = { ...side, live_words: { on: true, from: 'service:demo', sources: [live, charged] } }
    expect(draftOf(on, service).live).toBe('service:demo')
    expect(isChanged(on, service, { ...draftOf(on, service), live: 'engine:live' })).toBe(true)
    expect(setRequest('listening', service, draftOf(on, service), charged, 0)).toEqual({
      for: 'listening', option: 'service:demo', model: 'demo-1', live_words: true, live_words_from: 'service:demo',
    })
  })

  it('opens an option as it stands, with live words off for a service nobody chose', () => {
    expect(draftOf(side, accurate).live).toBe('engine:live')
    expect(draftOf({ ...side, chosen: null, live_words: { on: true, sources: [live] } }, service).live).toBe('')
    expect(isChanged(side, service, draftOf(side, service))).toBe(false)
    expect(isChanged(side, service, { ...draftOf(side, service), model: 'demo-2' })).toBe(true)
    expect(isChanged(side, accurate, draftOf(side, accurate))).toBe(true)
  })

  it('asks for a download only with a size, and always says how live words stand', () => {
    expect(setRequest('listening', accurate, draftOf(side, accurate), live, 644)).toEqual({
      for: 'listening', option: 'engine:accurate', live_words: true, live_words_from: 'engine:live', download: true,
    })
    expect(setRequest('listening', service, draftOf(side, service), undefined, 0)).toEqual({
      for: 'listening', option: 'service:demo', model: 'demo-1', live_words: false,
    })
    // The empty voice is a choice too: the service's own.
    expect(setRequest('reading', service, { live: '', voice: '' }, undefined, 0))
      .toEqual({ for: 'reading', option: 'service:demo', voice: '' })
    expect(setRequest('reading', { ...service, types_model: true }, { live: '', address: 'https://a.example/v1', model: 'm' }, undefined, 0))
      .toEqual({ for: 'reading', option: 'service:demo', model: 'm', address: 'https://a.example/v1' })
  })

  it('says nothing of a key the person did not touch, and shows the kept one at its own address alone', () => {
    const server: Choice = { ...service, id: 'address', types_model: true, address: 'https://a.example/v1' }
    const chosen: SideChoices = { ...side, chosen: 'address', options: [server] }
    const hidden = { ...server, key_kept: true as const }
    const known = { ...hidden, key_ref: 'secret://MINE' }
    const at = (option: Choice, edits = {}) => ({ ...draftOf(chosen, option), ...edits })
    const away = { address: 'https://b.example/v1' }

    expect(setRequest('listening', hidden, at(hidden), undefined, 0)).not.toHaveProperty('key_ref')
    expect(setRequest('listening', hidden, at(hidden, away), undefined, 0)).not.toHaveProperty('key_ref')
    expect(setRequest('listening', hidden, at(hidden, { keyRef: '' }), undefined, 0).key_ref).toBe('')
    expect(isChanged(chosen, hidden, at(hidden))).toBe(false)
    expect(isChanged(chosen, hidden, at(hidden, { keyRef: '' }))).toBe(true)
    expect(isChanged(chosen, server, at(server, { keyRef: '' }))).toBe(false)
    expect(isChanged(chosen, known, at(known, { keyRef: 'secret://OTHER' }))).toBe(true)

    expect(keyOf(hidden, at(hidden))).toEqual({ ref: undefined, kept: true, left: false })
    expect(keyOf(known, at(known, { address: 'https://a.example/v1/ ' }))).toEqual({ ref: 'secret://MINE', kept: false, left: false })
    expect(keyOf(known, at(known, away))).toEqual({ kept: false, left: true })
    expect(keyOf(known, at(known, { ...away, keyRef: 'secret://B' }))).toEqual({ ref: 'secret://B', kept: false, left: false })
    expect(keyOf(server, at(server, away))).toEqual({ kept: false, left: false })
  })

  it('moves the download of its own side only', () => {
    const choices = { listening: side, reading: side, memory: { unload_after_minutes: 5, loaded: [] } }
    const next = withProgress(choices, { for: 'reading', option: 'engine:piper', state: 'getting', received_bytes: 5, total_bytes: 10 })
    expect(next.reading.getting).toEqual({ option: 'engine:piper', received_bytes: 5, total_bytes: 10 })
    expect(next.listening.getting).toBeUndefined()
  })

  it('says what an option takes before it is opened', () => {
    expect(takes(accurate)).toBe('1 MB')
    expect(takes(service)).toBeNull()
    expect(takes({ ...service, needs: [{ kind: 'key', provider: 'demo', says: '' }] })).toBe('Needs a key')
    expect([43_649_301, 670_576_784, 1_432_647_067].map(megabytes)).toEqual(['44 MB', '671 MB', '1.4 GB'])
  })

  it('says a refusal without its code', () => {
    expect(problemMessage({ code: 'model_missing', message: 'Whisper base is not on this engine.' })).toBe('Whisper base is not on this engine.')
    expect(problemMessage(new Error('Could not connect: refused'))).toBe('Could not connect: refused')
  })
})

describe('what this page puts on the engine', () => {
  const engine = (answers: Record<string, unknown>) => {
    const call = vi.fn(async (id: string, _payload?: unknown) => answers[id])
    return { iii: { call } as unknown as ExtensionIii, call }
  }

  it('hands llm-router the reference of a key and the voice worker nothing', async () => {
    const { iii, call } = engine({
      'configuration::list': { configurations: [{ id: 'state' }, { id: 'models', metadata: { ui_form: 'llm-router' } }] },
      'configuration::get': { value: { providers: { demo: { base_url: 'https://demo.example' } } } },
    })
    await keepKey(iii, 'demo', 'secret://DEMO_API_KEY')
    const written = call.mock.calls.find(([id]) => id === 'configuration::set')
    expect(written?.[1]).toEqual({
      id: 'models',
      value: { providers: { demo: { base_url: 'https://demo.example', api_key: 'secret://DEMO_API_KEY' } } },
    })
    expect(call.mock.calls.some(([id]) => id.startsWith('voice::'))).toBe(false)
  })

  it('follows an install to its end, then says what was added', async () => {
    const { iii, call } = engine({
      'compose::add': { operation_id: 'op-1', status: 'running' },
      'compose::operation': { status: 'succeeded' },
    })
    await addWorker(iii, 'provider-demo', () => true)
    expect(call.mock.calls.map(([id]) => id)).toEqual(['compose::add', 'compose::operation', 'voice::choices::set'])
    expect(call.mock.calls[2][1]).toEqual({ added: { worker: 'provider-demo' } })
  })

  it('tells why an install failed and notes nothing', async () => {
    const { iii, call } = engine({
      'compose::add': { status: 'running' },
      'compose::operation': { status: 'failed', last_event: { detail: 'no space left' } },
    })
    await expect(addWorker(iii, 'provider-demo', () => true)).rejects.toThrow('no space left')
    expect(call.mock.calls.some(([id]) => id === 'voice::choices::set')).toBe(false)
  })
})

it("puts the person's own voices first", () => {
  const groups = voiceGroups([
    { id: '1', name: 'Milo', languages: ['en', 'not a tag'], gender: 'male' },
    { id: '2', name: 'Mira', languages: ['pt', 'en'], about: 'Calm', own: true },
  ], 'Demo')
  expect(groups).toEqual([
    { label: 'Your voices', options: [{ value: '2', label: 'Mira', description: 'Calm · Portuguese, English' }] },
    { label: 'Demo voices', options: [{ value: '1', label: 'Milo', description: 'male · English, not a tag' }] },
  ])
})
