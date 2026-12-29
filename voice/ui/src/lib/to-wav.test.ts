import { afterEach, describe, expect, it, vi } from 'vitest'
import { isWav, PATH_INSTEAD, toWav, wavOf } from './to-wav'

afterEach(() => vi.unstubAllGlobals())

/** A browser whose decoder answers `sound`, or can't read the file. */
function browser(sound: { rate: number; channels: number[][] } | null) {
  const asked: number[] = []
  class Offline {
    constructor(_channels: number, _length: number, rate: number) {
      asked.push(rate)
    }
    async decodeAudioData() {
      if (!sound) throw new DOMException('', 'EncodingError')
      return {
        sampleRate: sound.rate,
        numberOfChannels: sound.channels.length,
        duration: sound.channels[0].length / sound.rate,
        getChannelData: (channel: number) => Float32Array.from(sound.channels[channel]),
      }
    }
  }
  vi.stubGlobal('OfflineAudioContext', Offline)
  return asked
}

const MOST = 10 * 1024 * 1024
const samplesOf = (wav: Uint8Array) => Array.from(new Int16Array(wav.slice(44).buffer))

describe('toWav', () => {
  it('sends a WAV as it is, whatever it is called', async () => {
    const asked = browser(null)
    const wav = wavOf(Int16Array.from([1, 2, 3]))
    expect(await toWav(new File([wav], 'note.m4a'), MOST)).toEqual(wav)
    expect(asked).toEqual([])
  })

  it('writes what the browser decoded, with all channels in it', async () => {
    const asked = browser({ rate: 16000, channels: [[0.5, 0, 1], [0, 0, 1]] })
    const wav = await toWav(new File(['not a wav'], 'memo.m4a'), MOST)
    expect(asked).toEqual([16000])
    expect(isWav(wav)).toBe(true)
    expect(samplesOf(wav)).toEqual([8191, 0, 32767])
  })

  it('names the file that has no sound the browser can read', async () => {
    browser(null)
    await expect(toWav(new File(['words'], 'notes.txt'), MOST)).rejects.toThrow("can't read the sound in notes.txt")
  })

  it('says so when there is more than can be sent', async () => {
    browser({ rate: 16000, channels: [new Array(32000).fill(0)] })
    const oneSecond = 44 + 32000
    const refused = toWav(new File(['x'], 'long.m4a'), oneSecond)
    await expect(refused).rejects.toThrow('long.m4a has 0.0 minutes')
    await expect(refused).rejects.toThrow(PATH_INSTEAD)
  })

  it('has the browser read a WAV with packed sound, which the worker does not know', async () => {
    const packed = wavOf(Int16Array.from([1, 2, 3]))
    new DataView(packed.buffer).setUint16(20, 2, true)
    expect(isWav(packed)).toBe(false)
    browser({ rate: 16000, channels: [[1]] })
    expect(samplesOf(await toWav(new File([packed], 'old.wav'), MOST))).toEqual([32767])
  })
})

describe('wavOf', () => {
  it('has a header that says 16 kHz, mono, 16 bits and how long it is', () => {
    const wav = wavOf(Int16Array.from([1, -1, 300]))
    const view = new DataView(wav.buffer)
    expect(isWav(wav)).toBe(true)
    expect(view.getUint32(4, true)).toBe(wav.length - 8)
    expect([view.getUint16(20, true), view.getUint16(22, true)]).toEqual([1, 1])
    expect([view.getUint32(24, true), view.getUint32(28, true)]).toEqual([16000, 32000])
    expect([view.getUint16(32, true), view.getUint16(34, true)]).toEqual([2, 16])
    expect(view.getUint32(40, true)).toBe(6)
    expect(samplesOf(wav)).toEqual([1, -1, 300])
  })
})
