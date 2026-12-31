/**
 * The person speaks: the app records and sends the sound to the worker by itself, and nothing of it comes here. What is
 * known of it is how long it goes, and the words when the worker has somebody who writes them down.
 */
import { batch, createSignal, type IiiError, iii, type MicRecording, onCleanup } from '@iii-dev/native-ui'
import type { Recording, Spoken } from './api'
import { call, hear, say } from './api'

const MOST = 5 * 60
/** Somebody listens to the end of it, and may write it anew. */
const LAST_WORDS_MS = 120_000

const WHY: Record<string, string> = {
  denied: 'The microphone is not allowed. Allow Team chat to use it when you are asked, or in the settings.',
  busy: 'Something else is being recorded.',
  unsupported: 'This device has no microphone.',
  forbidden: 'Press the microphone again.',
}

/** Why it goes on no more, when that was not the person. */
const OVER: Record<string, string> = {
  limit: 'Five minutes is the most. Send it, or throw it away.',
  left: 'The recording stopped when you left.',
  interrupted: 'The recording was interrupted.',
  failed: 'Your machine could not be reached: the last of it is missing.',
}

export type As = 'voice' | 'words'

export function useRecorder(conversation: string) {
  const [on, setOn] = createSignal(false)
  const [seconds, setSeconds] = createSignal(0)
  const [words, setWords] = createSignal('')
  /** Why nobody writes the words down. Null: somebody does, or it is not known yet. */
  const [why, setWhy] = createSignal<string | null>(null)
  const [as, setAs] = createSignal<As>('voice')
  const [note, setNote] = createSignal<string | null>(null)
  const [isOver, setOver] = createSignal(false)
  const [busy, setBusy] = createSignal(false)
  let mic: MicRecording | null = null
  let id: string | null = null
  let heard = 0
  /** Another one for each recording: what an older one still says is not about this. */
  let turn = 0
  let ticks: ReturnType<typeof setInterval> | undefined

  const close = () => {
    turn += 1
    clearInterval(ticks)
    mic = null
    id = null
    setOn(false)
    setBusy(false)
  }
  /** Throws it away. */
  const drop = () => {
    const [was, sound] = [id, mic]
    close()
    void sound?.stop().catch(() => {})
    if (was) void call('voice::end', { id: was, as: 'drop' }).catch(() => {})
  }

  /** In the press itself: the app starts no recording without one. */
  const begin = async () => {
    if (on()) return
    turn += 1
    const mine = turn
    try {
      const now = await iii.mic.start({ seconds: MOST })
      if (mine !== turn) {
        void now.stop().catch(() => {})
        return
      }
      mic = now
      heard = 0
      const from = Date.now()
      batch(() => {
        setOn(true)
        setSeconds(0)
        setWords('')
        setWhy(null)
        setNote(null)
        setOver(false)
        setAs('voice')
      })
      ticks = setInterval(() => setSeconds(Math.min(MOST, (Date.now() - from) / 1000)), 500)
      void now.done.then(({ reason, seconds: all }) => {
        if (mine !== turn) return
        clearInterval(ticks)
        batch(() => {
          setOver(true)
          setSeconds(all)
          setNote(OVER[reason] ?? null)
        })
      })
      // The app keeps what is said until it knows where it goes.
      const begun = await call<Recording>('voice::begin', { conversation, words: true })
      if (mine !== turn) {
        void call('voice::end', { id: begun.id, as: 'drop' }).catch(() => {})
        return
      }
      id = begun.id
      if (!begun.words) setWhy(begun.why || 'Nobody writes down what is said.')
      await now.sendTo({
        fn: 'chat-client::voice::audio',
        args: { id: begun.id, seq: '$seq', pcm16: '$pcm', last: '$last' },
      })
    } catch (error) {
      if (mine !== turn) return
      drop()
      iii.ui.toast(WHY[(error as IiiError).code] ?? say(error), 'error')
    }
  }

  /** Ends it as a voice message or as words. Null: it did not work, and it can be asked for again. */
  const end = async (): Promise<{ voice?: Spoken; text?: string } | null> => {
    if (!id || busy()) return null
    const mine = turn
    setBusy(true)
    setNote(null)
    try {
      await mic?.stop()
      const ended = await call<{ voice?: Spoken; text?: string }>('voice::end', { id, as: as() }, LAST_WORDS_MS)
      return mine === turn ? ended : null
    } catch (error) {
      if (mine === turn) setNote(say(error))
      return null
    } finally {
      if (mine === turn) setBusy(false)
    }
  }

  const deaf = hear((event) => {
    // The engine may bring them in another order.
    if (event.type !== 'voice' || event.id !== id || event.seq <= heard) return
    heard = event.seq
    setWords(event.words)
  })
  onCleanup(() => {
    deaf()
    drop()
  })
  return { on, seconds, words, why, as, setAs, note, setNote, isOver, busy, setBusy, begin, end, drop, close }
}
export type Recorder = ReturnType<typeof useRecorder>
