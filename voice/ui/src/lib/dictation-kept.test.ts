import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { startCapture, type StartCaptureOptions } from './capture'
import { DictationController } from './dictation'
import type { DictationStopResponse, TranscriptEvent } from './types'

vi.mock('./capture', () => ({ startCapture: vi.fn(), MIC_DENIED: 'denied', MIC_INSECURE: 'insecure' }))
beforeEach(() => {
  vi.resetAllMocks()
  vi.stubGlobal('window', globalThis)
})
afterEach(() => vi.unstubAllGlobals())

const settle = async () => { for (let i = 0; i < 30; i++) await Promise.resolve() }
/** A worker that writes how many chunks it got; `fails` breaks one call. */
function rig() {
  let mic!: StartCaptureOptions
  let handler!: (event: TranscriptEvent) => void
  vi.mocked(startCapture).mockImplementation(async (options) => { mic = options; return { stop: async () => {} } })
  const sessions = new Map<string, number[]>()
  const discarded: string[] = []
  const fails: { opens?: Promise<void>; hang?: (id: string) => boolean; push?: (id: string, seq: number) => boolean; stop?: (id: string) => boolean; answer?: Partial<DictationStopResponse> } = {}
  const call = vi.fn(async (id: string, req: any) => {
    if (id.endsWith('::start')) { await fails.opens; const session_id = `s${sessions.size + 1}`; sessions.set(session_id, []); return { session_id } }
    if (id.endsWith('::push')) { if (fails.hang?.(req.session_id)) await new Promise(() => {}); if (fails.push?.(req.session_id, req.seq)) throw new Error('connection lost'); sessions.get(req.session_id)!.push(req.seq); return {} }
    if (req.discard) { discarded.push(req.session_id); return { text: '' } }
    if (fails.stop?.(req.session_id)) throw new Error('session_gone: the dictation is not open')
    return { session_id: req.session_id, text: `${sessions.get(req.session_id)!.length} chunks`, segments: [], duration_secs: 1, ...fails.answer }
  })
  const host = { iii: { browserId: 'b', on: (_: string, f: typeof handler) => { handler = f; return () => {} }, call } } as unknown as Host
  const controller = new DictationController(host)
  const say = async (chunks: number) => { for (let i = 0; i < chunks; i++) mic.onChunk({ pcm16: new Int16Array([i]) }); await settle() }
  return { controller, sessions, discarded, fails, say, mic: () => mic, emit: (event: Partial<TranscriptEvent>) => handler({ session_id: 's1', seq: 1, kind: 'final', text: '', segment: 0, timestamp_ms: 0, ...event }) }
}

describe('a dictation that was not written is kept', () => {
  it('writes all of it again when sound got lost on its way', async () => {
    const r = rig()
    r.fails.push = (id, seq) => id === 's1' && seq === 2
    await r.controller.start()
    await r.say(10)
    expect(await r.controller.stop()).toBe('10 chunks')
    expect(r.sessions.get('s2')).toEqual([0, 1, 2, 3, 4, 5, 6, 7, 8, 9])
    expect(r.discarded).toEqual(['s1'])
    expect(r.controller.getState().status).toBe('idle')
    expect(r.controller.getState().unwritten).toBeUndefined()
  })
  it('asks nothing twice when all of it arrived', async () => {
    const r = rig()
    await r.controller.start()
    await r.say(3)
    expect(await r.controller.stop()).toBe('3 chunks')
    expect(r.sessions.size).toBe(1)
  })
  it('offers it again, with what was heard, and puts nothing anywhere meanwhile', async () => {
    const r = rig()
    r.fails.answer = { text: 'Half of it', error: 'The service is down.' }
    await r.controller.start()
    await r.say(3)
    expect(await r.controller.stop()).toBe('')
    expect(r.controller.getState()).toMatchObject({ status: 'error', unwritten: { why: 'The service is down.', heard: 'Half of it' } })
    // Still down: it stays.
    expect(await r.controller.writeAgain()).toBe('')
    expect(r.controller.getState().unwritten).toEqual({ why: 'The service is down.', heard: 'Half of it', others: 0 })
    r.fails.answer = {}
    expect(await r.controller.writeAgain()).toBe('3 chunks')
    expect(r.controller.getState().status).toBe('idle')
    expect(r.controller.getState().unwritten).toBeUndefined()
    expect(await r.controller.writeAgain()).toBe('')
  })
  it('keeps it when the worker ends the dictation, or forgot it', async () => {
    for (const how of ['event', 'stop'] as const) {
      const r = rig()
      await r.controller.start()
      await r.say(4)
      r.emit({ text: 'First sentence.' })
      if (how === 'event') r.emit({ kind: 'error', seq: 2, reason: 'It could not write.' })
      else { r.fails.stop = (id) => id === 's1'; expect(await r.controller.stop()).toBe('') }
      expect(r.controller.getState().unwritten?.heard).toBe('First sentence.')
      expect(await r.controller.writeAgain()).toBe('4 chunks')
    }
  })
  it('throws it away when the person does, also while it is written again', async () => {
    const r = rig()
    r.fails.answer = { text: '', error: 'Down.' }
    await r.controller.start()
    await r.say(2)
    await r.controller.stop()
    r.fails.answer = {}
    const again = r.controller.writeAgain()
    await r.controller.cancel()
    expect(await again).toBe('')
    expect(r.controller.getState().status).toBe('idle')
    expect(r.controller.getState().unwritten).toBeUndefined()
    // And the next one works.
    await r.controller.start()
    await r.say(1)
    expect(await r.controller.stop()).toBe('1 chunks')
  })
  it('notices sound that never got away: too slow a line, or a session that opens late', async () => {
    const slow = rig()
    vi.useFakeTimers()
    try {
      slow.fails.hang = (id) => id === 's1'
      await slow.controller.start()
      await slow.say(8)
      const text = slow.controller.stop()
      await vi.advanceTimersByTimeAsync(2_500)
      expect(await text).toBe('8 chunks')
      expect(slow.sessions.has('s2')).toBe(true)
    } finally { vi.useRealTimers() }

    const late = rig()
    let open!: () => void
    late.fails.opens = new Promise<void>((resolve) => { open = resolve })
    const started = late.controller.start()
    await settle()
    await late.say(310)
    open()
    await started
    expect(await late.controller.stop()).toBe('310 chunks')
  })
  it('keeps it when it ends by itself, as after a long silence', async () => {
    const r = rig()
    await r.controller.start()
    await r.say(4)
    r.emit({ kind: 'closed' })
    expect(r.controller.getState().unwritten?.why).toBe('It ended before you did.')
    expect(await r.controller.writeAgain()).toBe('4 chunks')
  })
  it('stays while something else is dictated, and is not mixed up with it', async () => {
    const r = rig()
    r.fails.answer = { text: 'Half', error: 'Down.' }
    await r.controller.start()
    await r.say(3)
    await r.controller.stop()
    r.fails.answer = {}
    await r.controller.start()
    expect(r.controller.getState()).toMatchObject({ status: 'listening', unwritten: { heard: 'Half' } })
    await r.say(5)
    expect(await r.controller.writeAgain()).toBe('')
    expect(await r.controller.stop()).toBe('5 chunks')
    expect(r.controller.getState().unwritten?.heard).toBe('Half')
    expect(await r.controller.writeAgain()).toBe('3 chunks')
    expect(r.controller.getState().unwritten).toBeUndefined()
  })
  it('keeps each one that failed until the person decided about it', async () => {
    const r = rig()
    for (const [chunks, heard] of [[3, 'First'], [5, 'Second'], [2, 'Third']] as const) {
      r.fails.answer = { text: heard, error: 'Down.' }
      await r.controller.start()
      await r.say(chunks)
      expect(await r.controller.stop()).toBe('')
    }
    expect(r.controller.getState().unwritten).toMatchObject({ heard: 'Third', others: 2 })
    r.controller.dismissUnwritten()
    // Still down: it keeps its place, and the one behind it too.
    expect(await r.controller.writeAgain()).toBe('')
    expect(r.controller.getState().unwritten).toMatchObject({ heard: 'Second', others: 1 })
    r.fails.answer = {}
    expect(await r.controller.writeAgain()).toBe('5 chunks')
    expect(r.controller.getState()).toMatchObject({ status: 'idle', unwritten: { heard: 'First', others: 0 } })
    expect(await r.controller.writeAgain()).toBe('3 chunks')
    expect(r.controller.getState().unwritten).toBeUndefined()
  })
  it('is kept once, when the worker says twice that it failed', async () => {
    const r = rig()
    r.fails.answer = { text: 'Half', error: 'Down.' }
    await r.controller.start()
    await r.say(3)
    const stopped = r.controller.stop()
    r.emit({ kind: 'error', reason: 'Down.' })
    // It is over once: whoever keeps its place would give it away before the answer.
    expect(r.controller.getState()).toMatchObject({ status: 'stopping', unwritten: undefined })
    await stopped
    expect(r.controller.getState()).toMatchObject({ status: 'error', unwritten: { why: 'Down.', heard: 'Half', others: 0 } })
  })
  it('is not over before all of it was written again, though a sentence failed meanwhile', async () => {
    const r = rig()
    r.fails.push = (id, seq) => id === 's1' && seq === 2
    await r.controller.start()
    await r.say(10)
    const seen: string[] = []
    r.controller.subscribe(() => seen.push(r.controller.getState().status))
    const stopped = r.controller.stop()
    r.emit({ kind: 'error', reason: 'Down.' })
    expect(await stopped).toBe('10 chunks')
    expect([...new Set(seen)]).toEqual(['stopping', 'idle'])
    expect(r.controller.newestKept()).toBeNull()
  })
  it('says so when sound got lost of one that is too long to be sent again', async () => {
    const r = rig()
    r.fails.push = (_, seq) => seq === 2
    await r.controller.start()
    await r.say(18_001)
    expect(await r.controller.stop()).toBe('18000 chunks')
    expect(r.sessions.size).toBe(1)
    expect(r.controller.getState()).toMatchObject({ status: 'idle', outcome: expect.stringContaining('words may be missing') })
  })
  it('can be thrown away without ending the one that runs', async () => {
    const r = rig()
    r.fails.answer = { text: '', error: 'Down.' }
    await r.controller.start()
    await r.say(1)
    await r.controller.stop()
    r.fails.answer = {}
    await r.controller.start()
    r.controller.dismissUnwritten()
    expect(r.controller.getState().status).toBe('listening')
    expect(r.controller.getState().unwritten).toBeUndefined()
    await r.controller.cancel()
  })
  it('lets a Finish join the writing that runs, and says whether a text comes', async () => {
    const r = rig()
    r.fails.answer = { text: '', error: 'Down.' }
    await r.controller.start()
    await r.say(2)
    await r.controller.stop()
    r.fails.answer = {}
    const again = r.controller.writeAgain()
    const brings = r.controller.bringsText()
    expect(r.controller.stop()).toBe(again)
    expect(await again).toBe('2 chunks')
    expect(await brings).toBe(true)
    expect(await r.controller.bringsText()).toBe(false)
  })
  it('keeps nothing of a cancelled dictation', async () => {
    const r = rig()
    r.fails.push = () => true
    await r.controller.start()
    await r.say(2)
    await r.controller.cancel()
    expect(r.sessions.size).toBe(1)
    expect(r.controller.getState().unwritten).toBeUndefined()
  })
  it('says while it listens that the microphone hears nothing', async () => {
    const r = rig()
    await r.controller.start()
    r.mic().onSilence?.('muted')
    expect(r.controller.getState()).toMatchObject({ status: 'listening', silence: expect.stringContaining('muted') })
    r.mic().onSilence?.(null)
    expect(r.controller.getState().silence).toBeUndefined()
  })
})
