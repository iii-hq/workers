import * as React from 'react'
import {
  addActiveTime,
  dismiss,
  type EmailPromptRecord,
  loadRecord,
  saveRecord,
  shouldPrompt,
  snooze,
  subscribed,
} from '@/lib/email-prompt'

/** How often active time is banked while the tab is on screen. */
const TICK_MS = 15_000

/** No click or key for this long: the person is not in the middle of something. */
export const QUIET_MS = 60_000

/**
 * Whether the page is at rest, so the prompt interrupts nothing: no click or
 * key lately, no field in use and no other dialog open.
 */
export function atRest(
  lastInput: number,
  now: number,
  doc: Document = document,
): boolean {
  if (now - lastInput < QUIET_MS) return false
  if (doc.querySelector('[role="dialog"], [role="alertdialog"]')) return false
  const active = doc.activeElement as HTMLElement | null
  return !(
    active &&
    (active.isContentEditable ||
      /^(INPUT|TEXTAREA|SELECT)$/.test(active.tagName))
  )
}

/**
 * Counts time this tab spends on screen and opens the email prompt once it has
 * earned one.
 *
 * `document.hidden` is the whole definition of active: a console left open on
 * another desktop is not usage. The record is banked every tick rather than on
 * unload, so a closed laptop keeps the minutes it actually earned.
 */
export function useEmailPrompt(): {
  open: boolean
  onSnooze: () => void
  onDismiss: () => void
  onSubscribed: () => void
  onRetryLater: () => void
  onClose: () => void
} {
  const [record, setRecord] = React.useState<EmailPromptRecord>(loadRecord)
  const [open, setOpen] = React.useState(false)
  // Set when the list could not take the address right now. Memory only, so
  // the record stays `pending` with no snooze and the next run asks again.
  const [deferred, setDeferred] = React.useState(false)

  // The last click or key; none yet reads as long ago, so a prompt earned in
  // an earlier run opens as the console loads.
  const lastInput = React.useRef(0)

  // From what is stored, not this tab's copy: "Don't ask again" in one tab
  // must not be written back as `pending` by another.
  const update = React.useCallback(
    (next: (current: EmailPromptRecord) => EmailPromptRecord) => {
      setRecord(() => {
        const current = loadRecord()
        const updated = next(current)
        if (updated !== current) saveRecord(updated)
        return updated
      })
    },
    [],
  )

  React.useEffect(() => {
    const touched = () => {
      lastInput.current = Date.now()
    }
    window.addEventListener('pointerdown', touched, true)
    window.addEventListener('keydown', touched, true)
    return () => {
      window.removeEventListener('pointerdown', touched, true)
      window.removeEventListener('keydown', touched, true)
    }
  }, [])

  React.useEffect(() => {
    if (record.status !== 'pending') return
    let last = Date.now()
    const tick = () => {
      const now = Date.now()
      const elapsed = now - last
      last = now
      if (document.hidden) return
      update((current) => addActiveTime(current, elapsed, TICK_MS))
    }
    const timer = window.setInterval(tick, TICK_MS)
    // A tab coming back on screen must not bank the time it was away for.
    const onVisibility = () => {
      last = Date.now()
    }
    document.addEventListener('visibilitychange', onVisibility)
    return () => {
      window.clearInterval(timer)
      document.removeEventListener('visibilitychange', onVisibility)
    }
  }, [record.status, update])

  React.useEffect(() => {
    // Opening is one-way here: once shown, only a decision closes it, so a
    // later tick cannot reopen the dialog under the operator. It waits for
    // the page to be at rest; the next tick looks again.
    const now = Date.now()
    if (
      !open &&
      !deferred &&
      shouldPrompt(record, now) &&
      atRest(lastInput.current, now)
    ) {
      setOpen(true)
    }
  }, [open, deferred, record])

  return {
    open,
    onSnooze: () => {
      setOpen(false)
      update((current) => snooze(current, Date.now()))
    },
    onDismiss: () => {
      setOpen(false)
      update(dismiss)
    },
    // Saved at once but left open: the dialog goes on to ask the person to
    // confirm from their inbox, and a reload before they close it must not
    // ask for the address again.
    onSubscribed: () => update(subscribed),
    onRetryLater: () => {
      setOpen(false)
      setDeferred(true)
    },
    onClose: () => setOpen(false),
  }
}
