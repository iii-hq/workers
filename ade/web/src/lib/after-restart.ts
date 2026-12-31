/**
 * What the messages you queued do after a restart: the Chat setting
 * `queue.go_on_after_restart` of the harness, for every device.
 */

export const AFTER_RESTART_TITLE = 'Queue after a restart'

export const AFTER_RESTART_DESCRIPTION = {
  wait: 'When iii or an agent starts again, what you queued waits until you resume or write.',
  goOn: 'When iii or an agent starts again, a chat with queued messages goes on by itself.',
}

/** Null when the harness sent none (an older one), whose row then hides. */
export function parseGoOnAfterRestart(
  settings: Record<string, unknown> | null | undefined,
): boolean | null {
  const raw = settings?.queue
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  return (raw as Record<string, unknown>).go_on_after_restart === true
}
