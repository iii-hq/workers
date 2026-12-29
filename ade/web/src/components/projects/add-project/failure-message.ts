/**
 * What went wrong on the "Add project" page is told in the corner, over a part
 * of the page. It goes once the page shows something else: another step, or
 * other words, or when the next one comes.
 */
import { stackedToast, toastManager } from '@/components/ui/Toast'

let told: { id: string; goes: boolean } | null = null
/** What the page shows; `null` while there is none. */
let shown: string | null = null

function closeIfItGoes(): void {
  if (!told?.goes) return
  toastManager.close(told.id)
  told = null
}

/** The page shows this step with these words now. */
export function pageShows(step: string, words: string): void {
  const next = JSON.stringify([step, words])
  if (next === shown) return
  shown = next
  closeIfItGoes()
}

/** What is told from now on, or stands there, is no longer over a page. */
export function pageCloses(): void {
  shown = null
  if (told) told.goes = false
}

/**
 * For what is started now. When the page shows something else by the time it
 * fails, the message stays, as nobody could read it before the next key.
 */
export function failureTeller(): (title: string, description: string) => void {
  const about = shown
  return (title, description) => {
    closeIfItGoes()
    const id = toastManager.add(
      stackedToast({ type: 'error', title, description }),
    )
    told = { id, goes: about !== null && about === shown }
  }
}

export function reportFailure(title: string, description: string): void {
  failureTeller()(title, description)
}
