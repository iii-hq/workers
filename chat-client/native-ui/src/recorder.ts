/**
 * The person speaks: the app records and sends the sound to the worker by itself, and nothing of it comes here. What is
 * known of it is how long it goes, and the words when the worker has somebody who writes them down.
 */
import { batch, createSignal, type IiiError, iii, type MicRecording } from '@iii-dev/native-ui'
import type { Recording, Spoken } from './api'
import { act, call, hear, say } from './api'
import { newId } from './uuid'

const MOST = 5 * 60
/** Somebody listens to the end of it, and may write it anew. */
const LAST_WORDS_MS = 120_000
/** The worker throws away after five minutes what waits for the person. As a voice message it stays. */
const BECOMES_A_FILE = 4 * 60_000
const TRIES_AGAIN = 30_000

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

/** The worker names whole seconds: the app heard at most so much more of them when nothing is missing. */
const SLACK = 1.25
const NOBODY = 'Nobody writes down what is said.'

export type As = 'voice' | 'words'
/** Who would write the words down, is not on this machine, and waits for a yes. */
interface Asks {
  service: string
  name: string
}
interface Begun extends Recording {
  ask: Asks | null
}

/** Whoever makes one drops it when its field is left. */
export function createRecorder(conversation: string) {
  const [on, setOn] = createSignal(false)
  const [seconds, setSeconds] = createSignal(0)
  const [words, setWords] = createSignal('')
  /** Why nobody writes the words down. Null: somebody does, or it is not known yet. */
  const [why, setWhy] = createSignal<string | null>(null)
  const [asks, setAsks] = createSignal<Asks | null>(null)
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
  let isStarting = false
  /** The message it becomes: sent again, because the answer was lost, it is the same one. */
  let message = ''
  /** The worker has it as a voice message, and as nothing else after that. */
  let spoken: Spoken | undefined
  let filing: ReturnType<typeof setTimeout> | undefined
  /** On its way to that. */
  let filed: Promise<void> | undefined
  let deaf = () => {}

  const close = () => {
    turn += 1
    clearInterval(ticks)
    clearTimeout(filing)
    deaf()
    mic = null
    id = null
    spoken = undefined
    setOn(false)
    setBusy(false)
  }
  /** Its file is one like any other, once the worker forgot the recording. */
  const unfile = () => {
    if (spoken) void call('file::drop', { id: spoken.file }).catch(() => {})
    spoken = undefined
  }
  const file = async () => {
    if (!id || spoken || busy()) return
    const mine = turn
    try {
      const { voice } = await call<{ voice: Spoken }>('voice::end', { id, as: 'voice' }, LAST_WORDS_MS)
      if (mine !== turn) return
      spoken = voice
      // Its sound is not at hand any more: nobody can write it down now.
      const none = asks()
      batch(() => {
        if (none) setWhy(`You did not let the sound go to ${none.name}.`)
        setAsks(null)
      })
    } catch {
      if (mine === turn) waits(TRIES_AGAIN)
    }
  }
  const waits = (ms: number) => {
    clearTimeout(filing)
    filing = setTimeout(() => {
      filed = file()
    }, ms)
  }
  /** Throws it away. */
  const drop = () => {
    const [was, sound] = [id, mic]
    unfile()
    close()
    void sound?.stop().catch(() => {})
    if (was) void call('voice::end', { id: was, as: 'drop' }).catch(() => {})
  }

  /** In the press itself: the app starts no recording without one. */
  const begin = async () => {
    // A second tap while the app asks the person is one too many, and no other recording.
    if (on() || isStarting) return
    turn += 1
    const mine = turn
    isStarting = true
    try {
      const now = await iii.mic.start({ seconds: MOST }).finally(() => {
        isStarting = false
      })
      if (mine !== turn) {
        void now.stop().catch(() => {})
        return
      }
      mic = now
      heard = 0
      message = newId()
      spoken = undefined
      filed = undefined
      deaf = hear((event) => {
        // The engine may bring them in another order.
        if (event.type !== 'voice' || event.id !== id || event.seq <= heard) return
        heard = event.seq
        setWords(event.words)
      })
      const from = Date.now()
      batch(() => {
        setOn(true)
        setSeconds(0)
        setWords('')
        setWhy(null)
        setAsks(null)
        setNote(null)
        setOver(false)
        setAs('voice')
      })
      ticks = setInterval(() => setSeconds(Math.min(MOST, (Date.now() - from) / 1000)), 500)
      void now.done.then(({ reason, seconds: all }) => {
        if (mine !== turn) return
        clearInterval(ticks)
        waits(BECOMES_A_FILE)
        batch(() => {
          setOver(true)
          setSeconds(all)
          setNote(OVER[reason] ?? null)
        })
      })
      // The app keeps what is said until it knows where it goes.
      const begun = await call<Begun>('voice::begin', { conversation, words: true })
      if (mine !== turn) {
        void call('voice::end', { id: begun.id, as: 'drop' }).catch(() => {})
        return
      }
      id = begun.id
      if (!begun.words) setAs('voice')
      if (begun.ask) setAsks(begun.ask)
      else if (!begun.words) setWhy(begun.why || NOBODY)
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

  /** The person's yes: the words come, also of what was said before. */
  const agree = () =>
    act(async () => {
      const mine = turn
      const now = await call<Omit<Recording, 'id'>>('voice::agree', { id, service: asks()?.service })
      if (mine !== turn) return
      setAsks(null)
      if (!now.words) setWhy(now.why || NOBODY)
    }, 'agree')

  /**
   * Ends it as a voice message or as words. Null: it did not work, or the end of it is missing, and it can be asked for
   * again.
   */
  const end = async (): Promise<{ voice?: Spoken; text?: string } | null> => {
    if (!id || busy()) return null
    const mine = turn
    /** It stood there that some is missing, and the person sends it all the same. */
    const knows = note() === OVER.failed
    setBusy(true)
    setNote(null)
    try {
      await mic?.stop()
      const over = await mic?.done
      await filed
      if (mine !== turn) return null
      if (!knows && over?.reason === 'failed') throw new Error(OVER.failed)
      const what = as()
      const ended = spoken
        ? { voice: spoken }
        : await call<{ voice?: Spoken; text?: string }>('voice::end', { id, as: what }, LAST_WORDS_MS)
      if (mine !== turn) return null
      spoken = ended.voice
      if (!knows && spoken && (over?.seconds ?? 0) - spoken.seconds > SLACK) throw new Error(OVER.failed)
      if (what === 'voice') return ended
      const text = spoken?.words ?? ended.text
      if (!text) throw new Error('No words were heard. Send it as a voice message, or say it again.')
      unfile()
      return { text }
    } catch (error) {
      if (mine === turn) {
        setNote(say(error))
        waits(BECOMES_A_FILE)
      }
      return null
    } finally {
      if (mine === turn) setBusy(false)
    }
  }

  return {
    ...{
      on,
      seconds,
      words,
      why,
      asks,
      as,
      setAs,
      note,
      setNote,
      isOver,
      busy,
      setBusy,
      begin,
      agree,
      end,
      drop,
      close,
    },
    isBegun: () => on() || isStarting,
    message: () => message,
  }
}
export type Recorder = ReturnType<typeof createRecorder>
