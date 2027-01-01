/**
 * Whether the open microphone still hears: it can be unplugged, muted, or
 * taken by a call, and the recording then goes on with silence. After T3
 * Code's `apps/web/src/speech/browserPcmCapture.ts`, see
 * `THIRD_PARTY_NOTICES.md`.
 */

export type MicSilence = 'gone' | 'muted' | 'stopped'

/** A device that is set up anew is muted for a moment, and a context stopped for one goes on by itself. */
export const SILENCE_GRACE_MS = 1_000

type Track = Pick<MediaStreamTrack, 'muted' | 'readyState' | 'addEventListener' | 'removeEventListener'>
type Context = Pick<AudioContext, 'state' | 'resume' | 'addEventListener' | 'removeEventListener'>

/**
 * Tell `onChange` when nothing is heard any more, and `null` when it is again.
 * `hasSound` says whether sound still arrives: Windows calls some microphones
 * muted that work. The answer ends the watch.
 */
export function watchMicrophone(
  track: Track,
  context: Context,
  hasSound: () => boolean,
  onChange: (silence: MicSilence | null) => void,
): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined
  let said: MicSilence | null = null
  const say = (next: MicSilence | null) => {
    if (next === said) return
    said = next
    onChange(next)
  }
  const now = (): MicSilence | null => {
    if (track.readyState === 'ended') return 'gone'
    if (context.state !== 'running') return 'stopped'
    return track.muted && !hasSound() ? 'muted' : null
  }
  const check = () => {
    say(now())
    // One that only says it is muted is heard as soon as somebody speaks, without an event.
    if (track.muted && track.readyState !== 'ended') timer = setTimeout(check, SILENCE_GRACE_MS)
  }
  const look = () => {
    clearTimeout(timer)
    if (track.readyState === 'ended') {
      say('gone')
      return
    }
    if (context.state !== 'running') void context.resume().catch(() => {})
    if (!track.muted && context.state === 'running') say(null)
    else timer = setTimeout(check, SILENCE_GRACE_MS)
  }
  const events = ['ended', 'mute', 'unmute'] as const
  for (const event of events) track.addEventListener(event, look)
  context.addEventListener('statechange', look)
  look()
  return () => {
    clearTimeout(timer)
    for (const event of events) track.removeEventListener(event, look)
    context.removeEventListener('statechange', look)
  }
}
