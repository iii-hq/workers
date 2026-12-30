/**
 * What runs outside iii (design/mensagens.md §5.2, §5.6): its mark, and the `open` command of a Claude background
 * session. Outside iii is a source: grey and dashed, never an error. Stopping asks in one line, like the rest.
 */

import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { CircleDashed } from '@iii-workers/icons'
import { executePreview, isStale, requestPreview } from './api'
import type { ActivitySummary, Command } from './types'

/** The dashed circle of the source. */
export function OutsideGlyph({ size = 16 }: { size?: 16 }) {
  return <CircleDashed size={size} aria-hidden="true" />
}

/** What `open` answered for a Claude background session. */
export type OpenResult = { ok: true; spec: Record<string, unknown> } | { ok: false; headline: string; detail: string }

/**
 * `open` on an agent outside tmux (A31): the command answers the JSON of `claude::terminal::describe` in `message`.
 * A row that cannot be opened answers `not_openable`: it runs in another terminal and can only be stopped.
 */
export async function openInTerminal(host: Host, activity: ActivitySummary): Promise<OpenResult> {
  try {
    const preview = await requestPreview(host.iii, 'open', { activity_id: activity.id }, false)
    const answer = await executePreview(host.iii, preview.preview_id, `open-${activity.id}-${Date.now().toString(36)}`)
    if (isStale(answer)) return { ok: false, headline: "Couldn't open it", detail: 'It changed while you asked. Look at it again.' }
    const command = answer as Command
    const result = command.results?.[0]
    if (result?.reason === 'not_openable' || command.status === 'refused') return notOpenable()
    const message = result?.message ?? ''
    try {
      return { ok: true, spec: JSON.parse(message) as Record<string, unknown> }
    } catch {
      return { ok: false, headline: "Couldn't open it", detail: 'Its terminal did not say how to open it. It still runs where it was.' }
    }
  } catch (cause) {
    const text = errorMessage(cause)
    return /not_openable/.test(text) ? notOpenable() : { ok: false, headline: "Couldn't open it", detail: `${text} It still runs where it was.` }
  }
}

function notOpenable(): OpenResult {
  return { ok: false, headline: 'Running in another terminal', detail: "iii can't open it from here, or type into it. Answer it where it runs. You can stop it from here." }
}
