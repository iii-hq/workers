import { useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { getDefaultBackend } from '@/lib/backend'
import { subscribeObserved } from '@/lib/observe-events'
import { type HandedOut, handedOutSecrets, readHandedOut } from '@/lib/secrets'

export const HANDED_OUT = 'secrets::once::on-handed-out'
export const DISMISSED_KEY = 'iii:secrets:handed-out'
/** A browser's first look goes back this far, and never further afterwards. */
const FIRST_LOOK_MS = 24 * 60 * 60_000
/** The record has the last ten of each secret, so this is enough for a hundred. */
const REMEMBERED = 1000

/** What was dismissed in this browser, one by one: one time for all would also
 *  hide what nobody was shown. */
interface Dismissed {
  since: string
  keys: readonly string[]
}

function readDismissed(): Dismissed {
  try {
    const kept: unknown = JSON.parse(
      window.localStorage.getItem(DISMISSED_KEY) ?? 'null',
    )
    const { since, keys } = (kept ?? {}) as Partial<Dismissed>
    if (typeof since === 'string' && Array.isArray(keys)) return { since, keys }
  } catch {
    // A private window, or not ours: as on the first look.
  }
  const first = {
    since: new Date(Date.now() - FIRST_LOOK_MS).toISOString(),
    keys: [],
  }
  writeDismissed(first)
  return first
}

function writeDismissed(dismissed: Dismissed): void {
  try {
    window.localStorage.setItem(DISMISSED_KEY, JSON.stringify(dismissed))
  } catch {
    // Then what is dismissed comes back with the next load, for a day.
  }
}

const keyOf = ({ ref, at }: HandedOut) => `${ref} ${at}`

/**
 * Says in every open console that a saved secret went to a worker, for one
 * command. It was chosen on a card in one of them; whoever sits at another, or
 * didn't choose it, hears of it here. It stays until somebody dismisses it,
 * also after a reload: what this page didn't hear, the record says.
 */
export function HandedOutNotice({
  enabled = getDefaultBackend().id === 'real',
}: {
  enabled?: boolean
}) {
  const [events, setEvents] = useState<readonly HandedOut[]>([])
  const before = useRef<HTMLElement | null>(null)
  useEffect(() => {
    if (!enabled) return
    let live = true
    let stop: (() => void) | undefined
    let recordRead = false
    const add = (more: readonly HandedOut[]) => {
      if (!live || more.length === 0) return
      setEvents((all) => {
        const known = new Set(all.map(keyOf))
        const fresh = more.filter((each) => !known.has(keyOf(each)))
        return [...all, ...fresh].sort((a, b) => a.at.localeCompare(b.at))
      })
    }
    const readRecord = async () => {
      try {
        const all = await handedOutSecrets()
        recordRead = true
        const { since, keys } = readDismissed()
        add(
          all.filter((each) => each.at > since && !keys.includes(keyOf(each))),
        )
      } catch {
        // The secrets worker is away: the next one that goes out, or the next
        // load, reads it.
      }
    }
    void (async () => {
      try {
        const off = await subscribeObserved(
          HANDED_OUT,
          {},
          (event) => {
            const read = readHandedOut(event)
            if (read === null) return
            add([read])
            if (!recordRead) void readRecord()
          },
          { handler: 'iii::console::secret-handed-out' },
        )
        if (live) stop = off
        else off()
      } catch {
        // Then the record alone, at each load.
      }
      await readRecord()
    })()
    return () => {
      live = false
      stop?.()
    }
  }, [enabled])

  const dismiss = (button: HTMLElement) => {
    // What this page shows now, and no more: another may have come in since.
    const shown = events.map(keyOf)
    const { since, keys } = readDismissed()
    const all = [...new Set([...keys, ...shown])]
    writeDismissed({ since, keys: all.slice(-REMEMBERED) })
    // Back to where the person was: the button they pressed goes.
    if (button.ownerDocument.activeElement === button) before.current?.focus()
    setEvents((now) => now.filter((each) => !shown.includes(keyOf(each))))
  }
  const one = events.length === 1 ? events[0] : null

  return (
    // Below the connection's notice, whose buttons may be needed first.
    <div
      role="status"
      aria-live="polite"
      className="pointer-events-none fixed top-14 right-4 z-40 w-max max-w-[min(24rem,calc(100vw-2rem))]"
    >
      {events.length === 0 ? null : (
        <div className="pointer-events-auto flex items-start justify-between gap-3 rounded-lg bg-popover px-4 py-3 font-sans text-sm text-popover-foreground shadow-md ring-1 ring-popover-edge">
          <div className="min-w-0 flex-1 [overflow-wrap:anywhere]">
            {one ? (
              <p className="font-medium">
                Your saved {one.name} went to {one.worker}, once
              </p>
            ) : (
              <>
                <p className="font-medium">
                  Saved secrets went out, each of them once
                </p>
                <ul className="max-h-40 overflow-y-auto">
                  {events.map((each) => (
                    <li key={keyOf(each)}>
                      {each.name} to {each.worker}
                    </li>
                  ))}
                </ul>
              </>
            )}
            <p className="text-ink-faint">
              For a command somebody chose {one ? 'it' : 'them'} for. If you
              don't know of it, replace the key where it comes from.
            </p>
          </div>
          <Button
            type="button"
            variant="secondary"
            onFocus={(event) => {
              // Nothing when the window itself comes back.
              if (event.relatedTarget instanceof HTMLElement)
                before.current = event.relatedTarget
            }}
            // A click leaves the focus where it is, in every browser.
            onMouseDown={(event) => event.preventDefault()}
            onClick={(event) => dismiss(event.currentTarget)}
          >
            OK
          </Button>
        </div>
      )}
    </div>
  )
}
