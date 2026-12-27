/**
 * The console's Dictate shortcut, held or tapped: a chord held this long is
 * push-to-talk, and letting go finishes; a shorter one leaves the dictation
 * listening. Only the chord that started it counts: a Shift for a capital letter
 * or a Ctrl of another shortcut, pressed later, ends nothing, and neither does
 * any key when the command was run without one, from the palette.
 */
const KEY_HOLD_MS = 500

type Key = Pick<KeyboardEvent, 'key' | 'code'>
type Pressed = Key & Pick<KeyboardEvent, 'altKey' | 'ctrlKey' | 'metaKey' | 'shiftKey'>
const MODIFIERS = { Alt: 'altKey', Control: 'ctrlKey', Meta: 'metaKey', Shift: 'shiftKey' } as const

export function createCommandHold(now: () => number = Date.now) {
  /** By their place on the keyboard: a key can have another name as it is let go, Alt with Shift is Meta on Linux. */
  const down = new Set<string>()
  let startedAt: number | null = null
  return {
    keydown(event: Pressed) {
      // A Mac tells of no release while Cmd is down: what the event says is up is up.
      if (!event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey) down.clear()
      for (const [name, flag] of Object.entries(MODIFIERS)) {
        if (event[flag]) continue
        down.delete(`${name}Left`)
        down.delete(`${name}Right`)
      }
      const modifier = /^(Alt|Control|Meta|Shift)(Left|Right)$/.test(event.code)
      if (event.code && (modifier || event.key.toLowerCase() === 'd')) down.add(event.code)
    },
    /** The command started a dictation. */
    started() { startedAt = down.size ? now() : null },
    /** The command ended one. */
    ended() { startedAt = null },
    /** Whether this release finishes the dictation. */
    keyup(event: Pick<KeyboardEvent, 'code'>): boolean {
      if (!down.delete(event.code)) return false
      const since = startedAt
      startedAt = null
      return since !== null && now() - since >= KEY_HOLD_MS
    },
    /** The window lost the focus: no release will come. */
    reset() {
      down.clear()
      startedAt = null
    },
  }
}
