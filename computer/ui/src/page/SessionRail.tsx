/**
 * The navigation rail's session list: every live session in the order the
 * worker lists them (oldest first, by start time). Each row carries what
 * decides which desktop you are looking at — where it runs, the guest OS, the
 * coordinate space, and whether the live view is streaming — plus its stop
 * control beside a pointer. On a phone the row is one tall target that opens
 * the desktop, and Stop lives in the desktop's own header: a stop button
 * beside each row is a slip away from the thumb that meant to open it.
 * Selection follows the redesign's nav-row pattern: wash + accent bar +
 * stronger id, never color alone.
 */

import {
  Badge,
  Button,
  EmptyState,
  Skeleton,
  StatusDot,
} from '@iii-dev/console-ui'
import { ChevronRight } from '@iii-workers/icons'
import type { KeyboardEvent } from 'react'
import type { ComputerSessionInfo } from '../lib/computer'
import { describeEndpoint, formatAge, isSandbox } from '../lib/format'

export function sessionRow({ endpoint, ...row }: ComputerSessionInfo) {
  return { ...row, location: describeEndpoint(endpoint), sandbox: isSandbox(endpoint) }
}

export type SessionRow = ReturnType<typeof sessionRow>

interface SessionRailProps {
  sessions: SessionRow[]
  fresh: boolean
  selectedId: string | null
  loading: boolean
  busyId: string | null
  onSelect: (sessionId: string) => void
  /** Without it (a phone), rows open the desktop and carry no Stop. */
  onStop?: (session: SessionRow) => void
  /** Open the launcher from the empty list (narrow, where the stage is hidden). */
  onNew?: () => void
}

export function SessionRail({
  sessions,
  fresh,
  selectedId,
  loading,
  busyId,
  onSelect,
  onStop,
  onNew,
}: SessionRailProps) {
  if (sessions.length === 0) {
    if (loading) {
      return (
        <div className="cp-ui-rail-skel" aria-hidden>
          {[
            [60, 90],
            [75, 85],
            [40, 70],
          ].map(([id, meta], i) => (
            <div key={i} className="cp-ui-skel-row">
              <Skeleton style={{ width: `${id}%` }} />
              <Skeleton style={{ width: `${meta}%` }} />
            </div>
          ))}
        </div>
      )
    }
    return (
      <EmptyState
        compact
        title="No desktops yet"
        description="Ones you or agents start appear here live."
        action={
          onNew ? { label: 'Start a desktop', onClick: onNew } : undefined
        }
      />
    )
  }

  // Cheap roving nav: arrow keys step focus between sibling session rows.
  const onKeyDown = (event: KeyboardEvent<HTMLUListElement>) => {
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
    const rows = Array.from(
      event.currentTarget.querySelectorAll<HTMLButtonElement>(
        'button.cp-ui-rail-pick',
      ),
    )
    const index = rows.indexOf(document.activeElement as HTMLButtonElement)
    if (index === -1) return
    event.preventDefault()
    const next = index + (event.key === 'ArrowDown' ? 1 : -1)
    rows[Math.max(0, Math.min(rows.length - 1, next))]?.focus()
  }

  return (
    <ul className="cp-ui-nav-list" onKeyDown={onKeyDown}>
      {sessions.map((session) => {
        const selected = session.session_id === selectedId
        return (
          <li key={session.session_id}>
            <div className={`cp-ui-rail-row${selected ? ' active' : ''}`}>
              <button
                type="button"
                className="cp-ui-rail-pick"
                aria-current={selected ? 'true' : undefined}
                onClick={() => onSelect(session.session_id)}
              >
                <span className="cp-ui-rail-head">
                  <StatusDot
                    tone={fresh && session.screencast_active ? 'accent' : 'ink'}
                    pulse={fresh && session.screencast_active}
                    aria-hidden
                  />
                  <span className="cp-ui-rail-id">{session.session_id}</span>
                  <Badge variant="default">{session.os}</Badge>
                </span>
                <span className="cp-ui-rail-meta" title={session.location}>
                  {session.location} · {session.screen.width}x
                  {session.screen.height} · {formatAge(session.last_used_ms)}
                </span>
              </button>
              {onStop ? (
                <Button
                  variant="ghost"
                  size="sm"
                  className="cp-ui-rail-stop"
                  disabled={!fresh || busyId === session.session_id}
                  onClick={() => onStop(session)}
                >
                  Stop
                </Button>
              ) : (
                <ChevronRight
                  size={20}
                  className="cp-ui-rail-open"
                  aria-hidden
                />
              )}
            </div>
          </li>
        )
      })}
    </ul>
  )
}
