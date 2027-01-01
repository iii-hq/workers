/** The sound of a notice: two short notes, made here, so that there is no file to load. */

const LAST = 'chat-client:sound'
/** Many messages at once are one sound. */
const APART = 2_000
const NOTES = [
  { hertz: 660, at: 0 },
  { hertz: 880, at: 0.11 },
]
const LASTS = 0.24
const LOUD = 0.08

let audio: AudioContext | null = null

async function play(): Promise<void> {
  audio ??= new AudioContext()
  await audio.resume()
  for (const { hertz, at } of NOTES) {
    const start = audio.currentTime + at
    const note = audio.createOscillator()
    const volume = audio.createGain()
    note.frequency.value = hertz
    // Neither end of it clicks.
    volume.gain.setValueAtTime(0, start)
    volume.gain.linearRampToValueAtTime(LOUD, start + 0.012)
    volume.gain.exponentialRampToValueAtTime(0.0001, start + LASTS)
    note.connect(volume).connect(audio.destination)
    note.start(start)
    note.stop(start + LASTS)
  }
}

/** True for the first tab that asks, and not again a moment later. */
export function takesTurn(now: number): boolean {
  try {
    const last = Number(localStorage.getItem(LAST) ?? 0)
    // A clock that was set back does not silence it for long.
    if (now >= last && now - last < APART) return false
    localStorage.setItem(LAST, String(now))
  } catch {
    // Without storage each tab is alone.
  }
  return true
}

/** Heard once, however many tabs of the console are open. */
export async function ring(): Promise<void> {
  // A browser lets no page be heard that nobody touched yet: another tab may.
  if (typeof AudioContext === 'undefined' || navigator.userActivation?.hasBeenActive === false) return
  const once = async () => {
    if (takesTurn(Date.now())) await play()
  }
  try {
    // Only one tab at a time looks whether another was first.
    if (navigator.locks) await navigator.locks.request(LAST, once)
    else await once()
  } catch {
    // The notice is there without it.
  }
}
