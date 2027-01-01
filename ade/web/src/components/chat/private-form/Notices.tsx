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
  const owner = destination?.fixed_by
  /** What is so for this form only: always in sight. */
  const special: string[] = []
  if (view.replaces) {
    const where = view.replaces.elsewhere ? ' elsewhere' : ' in this chat'
    special.push(
      `Replaces the value saved${where} on ${formatDateTime(view.replaces.filled_at)}.`,
    )
  }
  if (view.newcomer) {
    const when = formatDateTime(view.newcomer.connected_at)
    special.push(
      view.newcomer.known
        ? `${view.for} connected after this chat began (${when}).`
        : `No one has filled a form for ${view.for} before. It connected at ${when}.`,
    )
  }
  if (short)
    special.push('An agent could guess a short key. Use a long, random one.')
  if (view.checks) {
    special.push(
      keep === 'once'
        ? `${view.for} sees this even if it refuses it. If saved, it can read it once more.`
        : `${view.for} checks this before it is saved, and sees it even if it refuses it.`,
    )
  }
  return (
    <div className="grid gap-1 text-body text-ink-faint empty:hidden">
      {special.map((note) => (
        <p key={note}>{note}</p>
      ))}
      {view.commands && (
        <p>
          This agent can run commands as you, so it could look for saved values
          on that computer.
        </p>
      )}
      {server && (
        <p>
          {owner
            ? `This is the password of “${owner}”, so it goes to `
            : 'The password goes to '}
          <bdi>{server}</bdi>.
        </p>
      )}
    </div>
  )
}
