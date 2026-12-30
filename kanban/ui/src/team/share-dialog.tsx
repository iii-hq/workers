import {
  type Host,
  ShadcnButton,
  ShadcnDialog,
  ShadcnDialogContent,
  ShadcnDialogDescription,
  ShadcnDialogTitle,
  ShadcnSkeleton,
} from '@iii-dev/console-ui'
import { useEffect, useRef, useState } from 'react'
import { useBoardFresh } from '../page-state'
import { announcePlanChange, api, plainError, type Shared } from '../shared'
import { Notice } from '../ui/feedback'
import type { Boards } from './boards'

/** What to move to the team board, and what to call it. */
export type ShareWhat = { name: string } & ({ project: string } | { tickets: string[] })

const argsOf = (what: ShareWhat) => ('project' in what ? { project: what.project } : { tickets: what.tickets })

const plural = (count: number) => `${count} ${count === 1 ? 'ticket' : 'tickets'}`

/** Moving a project or a ticket to the team board: first what would move, then the new keys. */
export function ShareDialog({
  host,
  boards,
  what,
  onClose,
}: {
  host: Host
  boards: Boards
  what: ShareWhat | null
  onClose: () => void
}) {
  // The last thing asked for stays while the dialog closes.
  const shown = useRef<ShareWhat | null>(null)
  if (what) shown.current = what
  const [plan, setPlan] = useState<Shared | null>(null)
  const [moved, setMoved] = useState<Shared | null>(null)
  const fresh = useBoardFresh()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    if (!what) return
    let cancelled = false
    setPlan(null)
    setMoved(null)
    setError(null)
    void api
      .share(host.iii, { ...argsOf(what), dry_run: true })
      .then((next) => {
        if (!cancelled) setPlan(next)
      })
      .catch((caught) => {
        if (!cancelled) setError(plainError(caught))
      })
    return () => {
      cancelled = true
    }
  }, [host, what])

  const move = async () => {
    if (!fresh || !what || busy) return
    setBusy(true)
    setError(null)
    try {
      setMoved(await api.share(host.iii, argsOf(what)))
      announcePlanChange()
    } catch (caught) {
      setError(plainError(caught))
    } finally {
      setBusy(false)
    }
  }
  const open = () => {
    const first = moved?.tickets[0]?.to
    boards.change('team', moved?.project_id ? { project: moved.project_id } : first ? { ticket: first } : undefined)
    onClose()
  }

  const name = shown.current?.name ?? ''
  const tickets = moved?.tickets ?? plan?.tickets ?? []
  return (
    <ShadcnDialog
      onOpenChange={(next: boolean) => {
        if (!next && !busy) onClose()
      }}
      open={what !== null}
    >
      <ShadcnDialogContent className="kb-dialog kb-team-dialog">
        <ShadcnDialogTitle className="kb-dialog__title">
          {moved ? `${name} is on the team board` : `Move ${name} to the team board?`}
        </ShadcnDialogTitle>
        <ShadcnDialogDescription className="kb-team-part__text">
          {moved
            ? 'The old keys still find them.'
            : `Everybody on ${boards.remote?.host ?? 'the'}’s team sees and edits it, with its comments and history. It leaves the board of this machine.`}
        </ShadcnDialogDescription>
        {error ? <Notice detail={error} title="Nothing moved" /> : null}
        {!plan && !error ? <ShadcnSkeleton className="kb-team-dialog__sk" /> : null}
        {tickets.length > 0 ? (
          <ul aria-label={plural(tickets.length)} className="kb-team-list kb-team-list--scroll">
            {tickets.map((ticket) => (
              <li className="kb-team-row" key={ticket.from}>
                <span className="kb-mono kb-team-row__key">
                  {ticket.to ? `${ticket.from} → ${ticket.to}` : ticket.from}
                </span>
                <span className="kb-team-row__name">{ticket.title}</span>
              </li>
            ))}
          </ul>
        ) : null}
        {plan && !moved && plan.detached.length > 0 ? (
          <p className="kb-team-part__text">
            {plan.detached.join(', ')} {plan.detached.length === 1 ? 'is a subtask' : 'are subtasks'} of a ticket that
            stays here, and will stand alone there.
          </p>
        ) : null}
        {plan && !moved && plan.untied.length > 0 ? (
          <p className="kb-team-part__text">
            {plan.untied.join(', ')} {plan.untied.length === 1 ? 'comes' : 'come'} after a ticket that will be on the
            other board, and will no longer say so.
          </p>
        ) : null}
        <footer className="kb-team-foot">
          {plan && !moved ? <span className="kb-team-row__hint">{plural(tickets.length)}</span> : null}
          <span className="kb-section__spacer" />
          <ShadcnButton disabled={busy} onClick={onClose} size="sm" type="button" variant="ghost">
            {moved ? 'Stay here' : 'Cancel'}
          </ShadcnButton>
          {moved ? (
            <ShadcnButton onClick={open} size="sm" type="button">
              Open it there
            </ShadcnButton>
          ) : (
            <ShadcnButton disabled={!fresh || !plan || busy} onClick={() => void move()} size="sm" type="button">
              {busy ? 'Moving…' : 'Move'}
            </ShadcnButton>
          )}
        </footer>
      </ShadcnDialogContent>
    </ShadcnDialog>
  )
}
