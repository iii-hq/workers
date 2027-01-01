import { formatDateTime } from '@iii-dev/console-ui/format'
import type { Keep, Values, View } from './model'

export function Notices({
  view,
  values,
  keep,
}: {
  view: View
  values: Values
  keep: Keep
}) {
  const destination = view.fields.find((field) => field.destination)
  const server = destination && values[destination.id].trim()
  const short = view.fields.some((field) => {
    const length = Array.from(values[field.id].trim()).length
    return field.kind === 'secret' && length > 0 && length < 8
  })
  const notes: string[] = []
  const owner = destination?.fixed_by
  const target = server ? (
    <span>
      {owner
        ? `This is the password of “${owner}”, so it goes to `
        : 'The password goes to '}
      <bdi>{server}</bdi>.
    </span>
  ) : null
  if (view.replaces) {
    const where = view.replaces.elsewhere ? ' elsewhere' : ' in this chat'
    notes.push(
      `Replaces the value saved${where} on ${formatDateTime(view.replaces.filled_at)}.`,
    )
  }
  if (view.newcomer) {
    const when = formatDateTime(view.newcomer.connected_at)
    notes.push(
      view.newcomer.known
        ? `${view.for} connected after this chat began (${when}).`
        : `No one has filled a form for ${view.for} before. It connected at ${when}.`,
    )
  }
  if (short)
    notes.push('An agent could guess a short key. Use a long, random one.')
  if (view.commands)
    notes.push(
      'This agent can run commands as you and could look for the vault and its key.',
    )
  if (view.checks) {
    notes.push(
      keep === 'once'
        ? `${view.for} sees this even if it refuses it. If saved, it can read it once more.`
        : `${view.for} checks this before saving, even if it refuses it.`,
    )
  }
  const lead = target ?? notes.shift()
  if (!lead) return null
  return (
    <div className="text-body text-ink-faint">
      {notes.length ? (
        <details>
          <summary className="cursor-pointer">
            {lead} <span>More ({notes.length})</span>
          </summary>
          {notes.map((note) => (
            <p key={note} className="mt-1">
              {note}
            </p>
          ))}
        </details>
      ) : (
        lead
      )}
    </div>
  )
}
