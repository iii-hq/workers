import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { RATE } from '../src/pcm'
import { COMES_BACK, MOST_SECONDS, Recorder } from '../src/recorder'

const fault = (code: string, message: string) => Object.assign(new Error(message), { code })
const spoken = { file: 'f1', seconds: 2, peaks: [100], words: 'tell me which build' }

function setup(answers: Record<string, (payload: never) => unknown> = {}) {
  const calls: [string, Record<string, unknown>][] = []
  const mic = { sound: (_: Float32Array) => {}, gone: () => {}, stopped: 0, last: new Float32Array(0) }
  const model = {
    call: async (name: string, payload: Record<string, unknown>) => {
      calls.push([name, payload])
      const answer = answers[name]
      if (answer) return answer(payload as never)
      if (name === 'voice::begin') return { id: 'r1', words: true, why: '' }
      if (name === 'voice::end')
        return payload.as === 'voice' ? { voice: spoken } : payload.as === 'words' ? { text: 'Tell me' } : {}
      return {}
    },
  }
  const recorder = new Recorder(model as never, async (onSound, onGone) => {
    mic.sound = onSound
    mic.gone = onGone
    return {
      stop: async () => {
        mic.stopped++
        onSound(mic.last)
      },
    }
  })
  const speak = (seconds: number, loudness = 0.3) => {
    for (let i = 0; i < Math.round(seconds * 10); i++) mic.sound(new Float32Array(RATE / 10).fill(loudness))
  }
  const of = (name: string) => calls.filter(([n]) => n === name).map(([, p]) => p)
  /** The bytes that the worker got, in their order, each piece once. */
  const got = () => {
    const pieces = new Map(of('voice::audio').map((p) => [p.seq as number, atob(p.pcm16 as string).length]))
    return { seqs: [...pieces.keys()], seconds: [...pieces.values()].reduce((a, b) => a + b, 0) / 2 / RATE }
  }
  return { recorder, calls, mic, speak, of, got, take: (key = 'c') => recorder.of(key).take }
}
const settle = () => vi.advanceTimersByTimeAsync(0)

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

describe('a recording', () => {
  it('brings all that was said to the worker, in pieces that follow each other, and becomes a voice message', async () => {
    const { recorder, speak, got, of, mic, take } = setup()
    recorder.start('c', 'c')
    expect(take()?.stage).toBe('opens')
    await settle()
    expect(take()?.stage).toBe('records')
    speak(2)
    await settle()
    mic.last = new Float32Array(RATE / 20).fill(0.3)
    expect(take()).toMatchObject({ seconds: 2, words: '' })
    expect(take()?.bars).toHaveLength(12)
    const used = recorder.use('c')
    expect(take()?.stage).toBe('ends')
    await settle()
    expect(await used).toEqual({ voice: spoken })
    expect(got().seconds).toBeCloseTo(2.05, 5)
    expect(got().seqs).toEqual(got().seqs.map((_, i) => i))
    expect([mic.stopped, of('voice::end')]).toEqual([1, [{ id: 'r1', as: 'voice' }]])
    expect(recorder.of('c')).toEqual({ take: null, thrown: false, wrong: null })
  })

  it('asks the worker for nothing before the person let the page hear them, and says how to allow it', async () => {
    const { calls } = setup()
    const model = { call: async (name: string) => void calls.push([name, {}]) }
    const recorder = new Recorder(model as never, () => Promise.reject(new DOMException('x', 'NotAllowedError')))
    recorder.start('c', 'c')
    await settle()
    expect(calls).toEqual([])
    expect(recorder.of('c')).toMatchObject({ take: null, wrong: expect.stringContaining('Allow it in the settings') })
  })

  it('loses nothing that is said before the worker answered', async () => {
    let answer: (value: unknown) => void = () => {}
    const { recorder, speak, got, of } = setup({ 'voice::begin': () => new Promise((ok) => (answer = ok)) })
    recorder.start('c', 'c')
    await settle()
    speak(3)
    await settle()
    expect(of('voice::audio')).toEqual([])
    answer({ id: 'r1', words: true, why: '' })
    await settle()
    expect(got()).toEqual({ seqs: [0], seconds: 3 })
  })

  it('sends the same piece again while the worker is away, and the rest after it', async () => {
    let away = true
    const { recorder, speak, got, of } = setup({
      'voice::audio': () => {
        if (away) throw fault('TIMEOUT', 'nobody there')
      },
    })
    recorder.start('c', 'c')
    await settle()
    speak(1)
    await vi.advanceTimersByTimeAsync(2_000)
    speak(1)
    const tried = of('voice::audio')
    expect(tried.length).toBeGreaterThan(1)
    expect(new Set(tried.map((p) => `${p.seq} ${(p.pcm16 as string).length}`)).size).toBe(1)
    away = false
    await vi.advanceTimersByTimeAsync(5_000)
    expect(got().seconds).toBeCloseTo(2, 5)
    expect(got().seqs).toEqual([0, 1])
  })

  it('becomes words, tidied by whoever writes them down', async () => {
    const { recorder, speak, of } = setup()
    recorder.start('c', 'c')
    await settle()
    speak(1)
    recorder.as('c', 'words')
    const used = recorder.use('c')
    await settle()
    expect(await used).toEqual({ text: 'Tell me' })
    expect(of('voice::end')).toEqual([{ id: 'r1', as: 'words' }])
  })

  it('stays when its end does not come, and can go another way', async () => {
    const { recorder, speak, take } = setup({
      'voice::end': ({ as }: { as: string }) => {
        if (as === 'words') throw fault('NO_ANSWER', 'Voice did not write down what you said.')
        return { voice: spoken }
      },
    })
    recorder.start('c', 'c')
    await settle()
    speak(1)
    recorder.as('c', 'words')
    const words = recorder.use('c')
    await settle()
    expect(await words).toBeNull()
    expect(recorder.of('c').wrong).toBe('Voice did not write down what you said.')
    expect(take()?.stage).toBe('kept')
    recorder.as('c', 'voice')
    const voice = recorder.use('c')
    await settle()
    expect(await voice).toEqual({ voice: spoken })
  })

  it('is whole when no words were heard: it says so, and can go as a voice message', async () => {
    const { recorder, speak, take, of } = setup({
      'voice::end': ({ as }: { as: string }) => {
        if (as === 'words') throw fault('NO_WORDS', 'Nothing was heard.')
        return { voice: { ...spoken, words: '' } }
      },
    })
    recorder.start('c', 'c')
    await settle()
    speak(1)
    recorder.as('c', 'words')
    const words = recorder.use('c')
    await settle()
    expect(await words).toBeNull()
    expect(recorder.of('c').wrong).toBe('No words were heard. Send it as a voice message, or say it again.')
    expect(take()?.stage).toBe('kept')
    recorder.as('c', 'voice')
    const voice = recorder.use('c')
    await settle()
    expect(await voice).toEqual({ voice: { ...spoken, words: '' } })
    expect(of('voice::end').map((p) => p.as)).toEqual(['words', 'voice'])
  })

  it('does not go out without its end as if it was whole: the person hears of it first', async () => {
    let full = false
    const { recorder, speak, take, of } = setup({
      'voice::audio': () => {
        if (full) throw fault('INVALID', 'Too much.')
      },
    })
    recorder.start('c', 'c')
    await settle()
    speak(1)
    await settle()
    full = true
    speak(0.1)
    const used = recorder.use('c')
    await settle()
    expect(await used).toBeNull()
    expect(of('voice::end')).toEqual([])
    expect(recorder.of('c').wrong).toBe('The end of it is missing. Too much.')
    expect(take()?.stage).toBe('kept')
    // Now they know.
    const again = recorder.use('c')
    await settle()
    expect(await again).toEqual({ voice: spoken })
  })

  it('says that its end is missing also when it was over already', async () => {
    let full = false
    const { recorder, speak, take } = setup({
      'voice::audio': () => {
        if (full) throw fault('INVALID', 'Too much.')
      },
    })
    recorder.start('c', 'c')
    await settle()
    speak(1)
    await settle()
    full = true
    speak(0.1)
    recorder.leave('c')
    await settle()
    expect(take()).toMatchObject({ stage: 'kept', note: 'The end of it is missing. Too much.' })
  })

  it('becomes a file soon after it could not be sent, before the worker throws it away', async () => {
    let away = true
    const { recorder, speak, of } = setup({
      'voice::end': () => {
        if (away) throw fault('TIMEOUT', 'nobody there')
        return { voice: spoken }
      },
    })
    recorder.start('c', 'c')
    await settle()
    speak(2)
    const used = recorder.use('c')
    await vi.advanceTimersByTimeAsync(10_000)
    expect(await used).toBeNull()
    // Still away the first time that it is tried by itself.
    await vi.advanceTimersByTimeAsync(40_000)
    away = false
    const before = of('voice::end').length
    await vi.advanceTimersByTimeAsync(60_000)
    expect(of('voice::end')).toHaveLength(before + 1)
    const again = recorder.use('c')
    await settle()
    expect(await again).toEqual({ voice: spoken })
    expect(of('voice::end')).toHaveLength(before + 1)
  })

  it('asks for its end again when the answer got lost', async () => {
    let times = 0
    const { recorder, speak } = setup({
      'voice::end': () => {
        if (++times < 3) throw fault('TIMEOUT', 'x')
        return { voice: spoken }
      },
    })
    recorder.start('c', 'c')
    await settle()
    speak(1)
    const used = recorder.use('c')
    await vi.advanceTimersByTimeAsync(5_000)
    expect(await used).toEqual({ voice: spoken })
  })
})

describe('the words of it', () => {
  const heard = (seq: number, words: string, id = 'r1') =>
    ({ type: 'voice', id, seq, words, seconds: 1, level: 50 }) as const

  it('are those of the newest event, whatever order they come in', async () => {
    const { recorder, take } = setup()
    recorder.start('c', 'c')
    await settle()
    recorder.hear(heard(2, 'tell me which'))
    recorder.hear(heard(1, 'tell'))
    recorder.hear(heard(9, 'somebody else', 'r2'))
    expect(take()?.words).toBe('tell me which')
  })

  it('are not there when nobody writes them down: it says why, and is a voice message', async () => {
    const { recorder, take } = setup({ 'voice::begin': () => ({ id: 'r1', words: false, why: 'Voice is not here.' }) })
    recorder.start('c', 'c')
    recorder.as('c', 'words')
    await settle()
    expect(take()).toMatchObject({ deaf: 'Voice is not here.', as: 'voice' })
  })
})

describe('a service that would write the words down', () => {
  const ask = { service: 'elevenlabs', name: 'ElevenLabs' }
  const begun = { 'voice::begin': () => ({ id: 'r1', words: false, why: '', ask }) }

  it('gets the sound only once the person let it, and until then there are no words to choose', async () => {
    const { recorder, speak, take, of } = setup({ ...begun, 'voice::agree': () => ({ words: true, why: '' }) })
    recorder.start('c', 'c')
    await settle()
    speak(1)
    await settle()
    recorder.as('c', 'words')
    expect(take()).toMatchObject({ stage: 'records', ask, deaf: '', as: 'voice' })
    expect(of('voice::agree')).toEqual([])
    await recorder.agree('c')
    expect(of('voice::agree')).toEqual([{ id: 'r1', service: 'elevenlabs' }])
    recorder.as('c', 'words')
    expect(take()).toMatchObject({ ask: null, deaf: '', as: 'words' })
    recorder.hear({ type: 'voice', id: 'r1', seq: 1, words: 'from the beginning', seconds: 1, level: 1 })
    expect(take()?.words).toBe('from the beginning')
  })

  it('says why it writes nothing down all the same, and what went wrong with the yes', async () => {
    let answer: () => unknown = () => {
      throw fault('TIMEOUT', 'Nobody there.')
    }
    const { recorder, take } = setup({ ...begun, 'voice::agree': () => answer() })
    recorder.start('c', 'c')
    await settle()
    await recorder.agree('c')
    expect([recorder.of('c').wrong, take()?.ask]).toEqual(['Nobody there.', ask])
    answer = () => ({ words: false, why: 'ElevenLabs has no key.' })
    await recorder.agree('c')
    expect(recorder.of('c')).toMatchObject({ wrong: null, take: { ask: null, deaf: 'ElevenLabs has no key.' } })
  })

  it('holds nothing up: it goes as a voice message, and as a file nobody can write it down any more', async () => {
    const { recorder, speak, take } = setup(begun)
    recorder.start('c', 'c')
    await settle()
    speak(1)
    recorder.leave('c')
    await settle()
    expect(take()).toMatchObject({ ask: null, deaf: 'You did not let the sound go to ElevenLabs.' })
    const used = recorder.use('c')
    await settle()
    expect(await used).toEqual({ voice: spoken })
  })
})

describe('a recording that ends by itself', () => {
  it('has at most five minutes', async () => {
    const { recorder, speak, got, take, mic } = setup()
    recorder.start('c', 'c')
    await settle()
    speak(MOST_SECONDS + 4)
    await vi.advanceTimersByTimeAsync(1_000)
    expect(take()).toMatchObject({
      stage: 'kept',
      note: 'A voice message has at most 5 minutes.',
      seconds: MOST_SECONDS,
    })
    expect([got().seconds, mic.stopped]).toEqual([MOST_SECONDS, 1])
  })

  it('keeps what was said until the microphone was taken out', async () => {
    const { recorder, speak, take, mic, got } = setup()
    recorder.start('c', 'c')
    await settle()
    speak(1)
    mic.gone()
    await settle()
    expect(take()).toMatchObject({ stage: 'kept', note: expect.stringContaining('microphone is gone') })
    expect(got().seconds).toBeCloseTo(1, 5)
  })

  it('is over when the person goes elsewhere, and waits there as a file', async () => {
    const { recorder, speak, take, of, mic } = setup()
    recorder.start('c', 'c')
    await settle()
    speak(1)
    recorder.leave('c')
    await settle()
    expect(take()).toMatchObject({ stage: 'kept', note: expect.stringContaining('stopped when you left') })
    expect([mic.stopped, of('voice::end')]).toEqual([1, [{ id: 'r1', as: 'voice' }]])
    // The worker made a file of it: the words are those it heard.
    recorder.as('c', 'words')
    const used = recorder.use('c')
    await settle()
    expect(await used).toEqual({ text: spoken.words })
    expect(of('voice::end')).toHaveLength(1)
  })

  it('is over when the person speaks somewhere else', async () => {
    const { recorder, speak, take } = setup()
    recorder.start('c', 'c')
    await settle()
    speak(1)
    recorder.start('d', 'c')
    await settle()
    expect([take('c')?.stage, take('d')?.stage]).toEqual(['kept', 'records'])
  })

  it('says when nothing at all is heard', async () => {
    const { recorder, speak, take } = setup()
    recorder.start('c', 'c')
    await settle()
    speak(4, 0)
    expect(take()?.note).toMatch(/Nothing is heard/)
    speak(1)
    expect(take()?.note).toBe('')
  })
})

describe('a recording that is thrown away', () => {
  it('can come back for a moment', async () => {
    const { recorder, speak, take, of } = setup()
    recorder.start('c', 'c')
    await settle()
    speak(2)
    recorder.throwAway('c')
    await settle()
    expect(recorder.of('c')).toMatchObject({ take: null, thrown: true })
    recorder.bringBack('c')
    expect(take()).toMatchObject({ stage: 'kept', seconds: 2 })
    await vi.advanceTimersByTimeAsync(COMES_BACK + 1)
    expect(of('voice::end')).toEqual([])
  })

  it('is gone after that, and at once when there was hardly anything in it', async () => {
    const { recorder, speak, of } = setup()
    recorder.start('c', 'c')
    await settle()
    speak(2)
    recorder.throwAway('c')
    await vi.advanceTimersByTimeAsync(COMES_BACK + 1)
    expect(recorder.of('c')).toEqual({ take: null, thrown: false, wrong: null })
    expect(of('voice::end')).toEqual([{ id: 'r1', as: 'drop' }])
    recorder.start('c', 'c')
    await settle()
    recorder.throwAway('c')
    expect(recorder.of('c').thrown).toBe(false)
  })

  it('leaves nothing with the worker when it was thrown away before the answer', async () => {
    let answer: (value: unknown) => void = () => {}
    const { recorder, of, mic } = setup({ 'voice::begin': () => new Promise((ok) => (answer = ok)) })
    recorder.start('c', 'c')
    await settle()
    recorder.throwAway('c')
    answer({ id: 'r1', words: true, why: '' })
    await settle()
    expect([mic.stopped, of('voice::end')]).toEqual([1, [{ id: 'r1', as: 'drop' }]])
  })

  it('leaves no file behind when it became one and is thrown away, or gives only its words', async () => {
    for (const as of ['throw', 'words'] as const) {
      const { recorder, of, speak } = setup()
      recorder.start('c', 'c')
      await settle()
      speak(2)
      recorder.leave('c')
      await settle()
      expect(of('voice::end')).toEqual([{ id: 'r1', as: 'voice' }])
      expect(of('file::drop')).toEqual([])
      if (as === 'throw') recorder.throwAway('c')
      else {
        recorder.as('c', 'words')
        expect(await recorder.use('c')).toEqual({ text: spoken.words })
      }
      await vi.advanceTimersByTimeAsync(COMES_BACK + 1)
      expect(of('file::drop')).toEqual([{ id: spoken.file }])
    }
  })

  it('is asked about before the page is left, as long as there is something in it', async () => {
    const listeners = new Map<string, (event: Event) => void>()
    vi.stubGlobal('addEventListener', (name: string, listener: () => void) => listeners.set(name, listener))
    vi.stubGlobal('removeEventListener', (name: string) => listeners.delete(name))
    const asks = () => {
      const event = new Event('beforeunload', { cancelable: true })
      listeners.get('beforeunload')?.(event)
      return event.defaultPrevented
    }
    const { recorder, speak } = setup()
    recorder.start('c', 'c')
    await settle()
    expect(asks()).toBe(false)
    speak(2)
    expect(asks()).toBe(true)
    recorder.leave('c')
    expect(asks()).toBe(true)
    recorder.throwAway('c')
    expect(asks()).toBe(false)
    recorder.bringBack('c')
    expect(asks()).toBe(true)
    const used = recorder.use('c')
    await settle()
    await used
    expect(asks()).toBe(false)
    expect(listeners.size).toBe(0)
    vi.unstubAllGlobals()
  })

  it('leaves nothing with the worker when the page is closed', async () => {
    const { recorder, speak, of, mic, take } = setup()
    recorder.start('c', 'c')
    await settle()
    speak(3)
    await settle()
    recorder.close()
    await settle()
    expect(of('voice::end')).toEqual([{ id: 'r1', as: 'drop' }])
    expect(mic.stopped).toBe(1)
    expect(take()).toBeNull()
  })
})
