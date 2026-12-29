import { afterEach, describe, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import {
  audioType,
  expandAudioAttachments,
  isAudioAttachment,
  TRANSCRIBE_FUNCTION_ID,
} from './audio'
import { classifyAttachment } from './index'
import { isPlainWav, toWav } from './wav'

afterEach(() => vi.unstubAllGlobals())

function recording(name = 'memo.m4a', type = 'audio/x-m4a'): Attachment {
  const file = new File(['sound'], name, { type })
  return { id: name, name, size: 5, type, file, attachmentId: `a_${name}` }
}
const wav = async () => new Uint8Array([1, 2, 3])

describe('isAudioAttachment', () => {
  it('goes by the type, and by the name only without one', () => {
    expect(isAudioAttachment(recording())).toBe(true)
    expect(isAudioAttachment({ name: 'note.OGG', type: '' })).toBe(true)
    expect(isAudioAttachment({ name: 'note.ogg', type: 'video/ogg' })).toBe(
      true,
    )
    expect(isAudioAttachment({ name: 'song.mp3', type: 'text/plain' })).toBe(
      false,
    )
    expect(isAudioAttachment({ name: 'film.webm', type: 'video/webm' })).toBe(
      false,
    )
    expect(classifyAttachment(recording())).toBe('audio')
    expect(classifyAttachment(recording('levels.csv', 'text/csv'))).toBe(
      'document',
    )
  })
})

describe('audioType', () => {
  it('gives a recording without a type the one of its name', () => {
    expect(audioType({ name: 'memo.M4A', type: '' })).toBe('audio/mp4')
    expect(audioType({ name: 'note.ogg', type: 'video/ogg' })).toBe('audio/ogg')
    expect(audioType({ name: 'memo.m4a', type: 'audio/x-m4a' })).toBe(
      'audio/x-m4a',
    )
    expect(audioType({ name: 'notes', type: '' })).toBe('')
  })
})

describe('expandAudioAttachments', () => {
  it('puts what is said into the message and says how long it is', async () => {
    const call = vi.fn(async () => ({
      text: ' Ship it on Friday. ',
      duration_secs: 63.4,
      model: 'parakeet-tdt-0.6b-v3',
    }))
    const { blocks, read, failures } = await expandAudioAttachments(
      [recording()],
      call,
      wav,
    )
    expect(call).toHaveBeenCalledWith(TRANSCRIBE_FUNCTION_ID, {
      audio_base64: 'AQID',
    })
    expect(blocks).toHaveLength(1)
    expect(blocks[0]).toMatch(
      /^<attached-file path="memo.m4a" size="5" format="transcript" length="1:03" written-by="parakeet-tdt-0.6b-v3">\n/,
    )
    expect(blocks[0]).toMatch(/\n\nShip it on Friday\.\n<\/attached-file>$/)
    expect(read).toEqual([
      { id: 'memo.m4a', label: 'memo.m4a · 1:03 · 18 chars' },
    ])
    expect(failures).toEqual([])
  })

  it('says that nobody spoke rather than nothing', async () => {
    const call = async () => ({ text: '', duration_secs: 4 })
    const { blocks, read } = await expandAudioAttachments(
      [recording()],
      call,
      wav,
    )
    expect(blocks[0]).toContain('No words were heard')
    expect(read[0].label).toBe('memo.m4a · 0:04 · no words')
  })

  it('names the reason of a recording that could not be read, and goes on', async () => {
    const call = vi.fn(async () => ({ text: 'Hello.', duration_secs: 1 }))
    const read_ = async (file: File) => {
      if (file.name === 'bad.m4a') throw new Error('no sound in it')
      return wav()
    }
    const out = await expandAudioAttachments(
      [recording('bad.m4a'), recording()],
      call,
      read_,
    )
    expect(out.failures).toEqual([
      { name: 'bad.m4a', reason: 'no sound in it' },
    ])
    expect(out.blocks[0]).toContain('id="a_bad.m4a" error="no sound in it"')
    expect(out.blocks[1]).toContain('Hello.')
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('asks a missing worker once, and shows the sentence of a refusal', async () => {
    const missing = vi.fn(async () => {
      throw {
        code: 'function_not_found',
        message: 'function voice::transcribe not found',
      }
    })
    const two = [recording('one.m4a'), recording('two.m4a')]
    const none = await expandAudioAttachments(two, missing, wav)
    expect(missing).toHaveBeenCalledTimes(1)
    expect(none.failures.map((f) => f.name)).toEqual(['one.m4a', 'two.m4a'])
    expect(none.failures[0].reason).toContain('compose::add worker=voice')

    const refused = async () => {
      throw new Error(
        'handler error: {"code":"listening_off","message":"Listening is off."}',
      )
    }
    const off = await expandAudioAttachments([recording()], refused, wav)
    expect(off.failures[0].reason).toBe('Listening is off.')
  })
})

describe('toWav', () => {
  /** A browser whose decoder answers these channels, or finds no sound. */
  function browser(rate: number, channels: number[][] | null) {
    vi.stubGlobal(
      'OfflineAudioContext',
      class {
        async decodeAudioData() {
          if (!channels) throw new DOMException('', 'EncodingError')
          return {
            sampleRate: rate,
            length: channels[0].length,
            duration: channels[0].length / rate,
            numberOfChannels: channels.length,
            getChannelData: (i: number) => Float32Array.from(channels[i]),
          }
        }
      },
    )
  }
  const memo = new File(['not a wav'], 'memo.m4a')
  const samples = (bytes: Uint8Array) =>
    Array.from(new Int16Array(bytes.slice(44).buffer))

  it('writes every channel the browser decoded into one, at 16 kHz', async () => {
    browser(16000, [
      [1, 0, -1],
      [0, 0, -1],
    ])
    const bytes = await toWav(memo, 1000)
    const view = new DataView(bytes.buffer)
    expect(isPlainWav(bytes)).toBe(true)
    expect(view.getUint32(24, true)).toBe(16000)
    expect(view.getUint32(40, true)).toBe(6)
    expect(samples(bytes)).toEqual([16384, 0, -32767])
    // A browser that kept the file's own rate.
    browser(32000, [[1, 0.5, 1, 0.5]])
    expect(samples(await toWav(memo, 1000))).toEqual([32767, 32767])
  })

  it('sends a plain WAV as it is and has a packed one read by the browser', async () => {
    browser(16000, [[1]])
    const plain = await toWav(memo, 1000)
    browser(16000, null)
    expect(await toWav(new File([plain], 'a.wav'), 1000)).toEqual(plain)
    const packed = plain.slice()
    new DataView(packed.buffer).setUint16(20, 2, true)
    await expect(toWav(new File([packed], 'b.wav'), 1000)).rejects.toThrow(
      'no sound it can read',
    )
  })

  it('refuses what is longer than can be written down at once', async () => {
    browser(16000, [new Array(1000).fill(0)])
    await expect(toWav(memo, 1000)).rejects.toThrow('send it in shorter parts')
  })

  it('makes a big WAV smaller rather than refusing it', async () => {
    browser(16000, [new Array(1000).fill(0)])
    const big = await toWav(memo, 10_000)
    expect(big.length).toBe(2044)
    browser(16000, [new Array(100).fill(0)])
    expect((await toWav(new File([big], 'stereo.wav'), 1000)).length).toBe(244)
  })

  it('looks at the length before it decodes hours of sound', async () => {
    browser(16000, null)
    const seconds = async () => 3 * 60 * 60
    await expect(toWav(memo, 1000, seconds)).rejects.toThrow('longer than')
  })
})
