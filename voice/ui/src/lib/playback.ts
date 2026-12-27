/** Audio belongs to the requesting browser, never a global worker playback. */
import { useEffect, useMemo, useSyncExternalStore } from 'react'
import { errorMessage } from '@iii-dev/console-ui/format'
import type { SpeakResponse } from './types'

export type PlaybackState =
  | { phase: 'idle' }
  | { phase: 'loading' }
  | { phase: 'speaking' }
  | { phase: 'error'; message: string }

/** Audio to play: the bytes, or the address of a sample the service hosts. */
export type Playable = Pick<SpeakResponse, 'audio_base64' | 'mime' | 'duration_secs' | 'words'> & {
  url?: string
  /** What of a chat message it says, for who shows it while it plays. */
  clip?: Clip
}

/** A stretch of a message that is read, and where it begins in what is said of the message. */
export interface Clip { message: string; start: number; text: string }

/** What is in the speaker now, and how far it is. */
export interface Playing { response: Playable; seconds: number; duration: number; rate: number; moving: boolean }

/** One instance per read-aloud control; stopping it cannot stop another client. */
export class BrowserPlayback {
  private state: PlaybackState = { phase: 'idle' }
  private audio: HTMLAudioElement | null = null
  private response: Playable | null = null
  private operation = 0
  private working = false
  private queue: Array<() => Promise<Playable>> = []
  private next: Promise<{ response: Playable } | { error: unknown }> | null = null
  private readonly listeners = new Set<() => void>()

  getState = () => this.state
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }

  private set(state: PlaybackState) {
    this.state = state
    this.tell()
  }

  private tell = () => { for (const listener of this.listeners) listener() }

  /** The clip that is heard now; null while one is made, and when nothing is read. */
  playing = (): Playing | null => {
    const { audio, response } = this
    if (!audio || !response || this.state.phase !== 'speaking') return null
    return { response, seconds: audio.currentTime, duration: audio.duration, rate: audio.playbackRate, moving: !audio.paused }
  }

  /** Go on at another second of the clip that is heard now, also when a headset's key had paused it. */
  seek = (seconds: number) => {
    const { audio, operation } = this
    if (!this.playing() || !audio) return
    audio.currentTime = seconds
    if (audio.paused) audio.play().catch((err: unknown) => {
      if (operation !== this.operation || this.audio !== audio) return
      this.stop()
      this.set({ phase: 'error', message: errorMessage(err) })
    })
  }

  private releaseAudio() {
    const audio = this.audio
    this.audio = null
    this.response = null
    if (!audio) return
    audio.onended = null
    audio.onerror = null
    audio.onplay = audio.onpause = audio.onseeked = null
    audio.pause()
    audio.removeAttribute('src')
    audio.load()
  }

  stop = () => {
    this.operation += 1
    this.queue = []
    this.next = null
    this.working = false
    this.releaseAudio()
    this.set({ phase: 'idle' })
  }

  play = async (synthesize: () => Promise<Playable>): Promise<void> => {
    this.stop()
    return this.start(synthesize, this.operation)
  }

  /** Append without interrupting the current clip; only one clip is prefetched. */
  enqueue = (synthesize: () => Promise<Playable>) => {
    if (this.state.phase === 'error') return
    if (this.queue.length >= 128) {
      this.stop()
      this.set({ phase: 'error', message: 'Read-aloud queue is full. Stop and read a shorter passage.' })
      return
    }
    this.queue.push(synthesize)
    if (!this.working) this.advance()
    else if (this.audio) this.prefetch()
  }

  private prefetch() {
    if (!this.next && this.queue.length) {
      const synthesize = this.queue.shift()!
      const operation = this.operation
      this.next = Promise.resolve().then(() => {
        if (operation !== this.operation) throw new Error('Read aloud cancelled.')
        return synthesize()
      }).then(
        (response) => ({ response }), (error: unknown) => ({ error }))
    }
  }

  private advance() {
    this.prefetch()
    const next = this.next
    this.next = null
    if (!next) { this.working = false; this.set({ phase: 'idle' }); return }
    void this.start(async () => {
      const result = await next
      if ('error' in result) throw result.error
      return result.response
    }, this.operation)
  }

  private async start(synthesize: () => Promise<Playable>, operation: number): Promise<void> {
    this.working = true
    this.set({ phase: 'loading' })
    let audio: HTMLAudioElement | null = null
    try {
      const response = await synthesize()
      if (operation !== this.operation) return
      if (!response.audio_base64 && !response.url) throw new Error('The voice worker returned no audio. Update it to enable browser playback.')
      const mime = response.mime ?? 'audio/mpeg'
      if (!/^audio\/[a-z0-9.+-]+$/i.test(mime)) throw new Error('The voice worker returned an unsupported audio type.')
      audio = new Audio(response.url ?? `data:${mime};base64,${response.audio_base64}`)
      this.audio = audio
      this.response = response
      // The keys of a headset or a keyboard pause it too.
      audio.onplay = audio.onpause = audio.onseeked = this.tell
      audio.onended = () => {
        if (operation !== this.operation || this.audio !== audio) return
        this.releaseAudio()
        this.advance()
      }
      audio.onerror = () => {
        if (operation !== this.operation || this.audio !== audio) return
        this.stop()
        this.set({ phase: 'error', message: 'Audio playback failed in this browser.' })
      }
      this.prefetch()
      await audio.play()
      // Stop, unmount or onended may have happened while play() was pending.
      if (operation === this.operation && this.audio === audio) this.set({ phase: 'speaking' })
    } catch (err) {
      if (operation !== this.operation || (audio && this.audio !== audio)) return
      this.stop()
      this.set({ phase: 'error', message: errorMessage(err) })
    }
  }
}

export function useBrowserPlayback() {
  const playback = useMemo(() => new BrowserPlayback(), [])
  const state = useSyncExternalStore(playback.subscribe, playback.getState, playback.getState)
  useEffect(() => () => playback.stop(), [playback])
  return { state, play: playback.play, enqueue: playback.enqueue, stop: playback.stop }
}
