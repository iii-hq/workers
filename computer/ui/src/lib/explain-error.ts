/**
 * The worker's errors are written for a log: one long sentence with the
 * cause, the fix and the escape hatch. A person reads a short headline and
 * the next step, so the ones we know are split into that shape here. The
 * raw text stays the fallback for anything we don't recognise.
 */

export interface ExplainedError {
  headline: string
  detail?: string
  /** A settings pane macOS can open from a link (`x-apple.systempreferences:`). */
  settingsUrl?: string
  settingsLabel?: string
}

const SCREEN_RECORDING_PANE =
  'x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture'
const ACCESSIBILITY_PANE =
  'x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility'

export function explainError(message: string): ExplainedError {
  if (/Screen Recording is not granted/i.test(message)) {
    return {
      headline: 'Screen Recording is off for this worker',
      detail:
        'Without it a screenshot shows only the wallpaper. Turn it on for the worker (or the app that launched it) in Privacy & Security, then start again. If capture already works, set screen_capture_preflight to false in the computer settings.',
      settingsUrl: SCREEN_RECORDING_PANE,
      settingsLabel: 'Open Screen Recording settings',
    }
  }
  if (/Accessibility is not granted|not trusted for accessibility/i.test(message)) {
    return {
      headline: 'Accessibility is off for this worker',
      detail:
        'Clicks and keys need it. Turn it on for the worker (or the app that launched it) in Privacy & Security, then start again.',
      settingsUrl: ACCESSIBILITY_PANE,
      settingsLabel: 'Open Accessibility settings',
    }
  }
  const refused = /failed to connect to (\S+?)(?:\/ws)?:\s.*(?:Connection refused|os error 61|ECONNREFUSED)/i.exec(message)
  if (refused) {
    return {
      headline: `Couldn't reach ${refused[1]}`,
      detail:
        'Nothing answered at that address. Check that the guest executor is running and that the host and port are right.',
    }
  }
  if (/a person has the wheel of this computer/i.test(message)) {
    return {
      headline: 'The wheel of this computer is taken',
      detail:
        'Something took it, the iii app or another program, so nothing was done. It works here again once it is given back; only the iii app and `iii call` can take it over.',
    }
  }
  // A long log line: lead with its first sentence, keep the rest as detail.
  const sentence = /^(.{20,160}?[.!?])\s+(.+)$/s.exec(message.trim())
  if (sentence) return { headline: sentence[1], detail: sentence[2] }
  return { headline: message }
}
