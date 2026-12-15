// What step 2 of Add a project is made of (canvas Ov16 and Ov19) besides its rows: the compose files and how they
// read, the editors a row opens in place, what happens next and the bar with the one action.

import type { Host } from '@iii-dev/console-ui'
import { Button, List, ListItem } from '@iii-dev/console-ui'
import { Circle, CircleDot } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { useCloud } from './api'
import { bestFile, COMPOSE_ISSUE, composeFile, liveOf, looksLikeTest, plural, sha7 } from './model'
import { Spinner, StepList } from './parts'
import type { ComposeFile, DeploymentList, Status } from './types'

/** The compose files to pick from: the repository's on GitHub before it is imported, else the worktree's. */
export const appFiles = (s: Status): ComposeFile[] =>
  [...(s.project?.importable?.manifests ?? s.compose_files ?? [])].sort(
    (a, b) => Number(looksLikeTest(a.path)) - Number(looksLikeTest(b.path)),
  )

/**
 * The file shown: the person's pick, else the environment's own (`own`: the one on screen, not the selection's).
 * `keepOwn` (an environment iii cloud has): its own file not in this folder stays its own, no other takes its place.
 */
export function pickFile(
  s: Status,
  picked: string | null,
  own: string | null | undefined,
  keepOwn = false,
): ComposeFile | undefined {
  const all = appFiles(s)
  const ok = all.filter((f) => f.choosable)
  const mine = ok.find((f) => f.path === picked)
  if (mine) return mine
  if (keepOwn && own && !all.some((f) => f.path === own)) return undefined
  const current = ok.find((f) => f.path === composeFile(own))
  // The environment's own file, unless it looks like a test file and one that does not exists (`bestFile`): among
  // test-looking files only, the environment keeps its own.
  const best = bestFile(ok)
  const keep = current && (!looksLikeTest(current.path) || !best || looksLikeTest(best.path))
  return keep ? current : best
}

export function fileNote(f: ComposeFile, recommended: boolean, suggest = true): string {
  return [
    recommended ? 'Recommended' : null,
    looksLikeTest(f.path) ? 'Looks like a test file' : null,
    f.has_cloud_block === true
      ? 'Has its iii cloud settings'
      : f.has_cloud_block === false
        ? 'No iii cloud settings, so iii cloud picks them'
        : null,
    f.workers != null ? plural(f.workers, 'worker') : null,
    suggest && f.suggested_environment ? `as ${f.suggested_environment}` : null,
    f.choosable ? null : (COMPOSE_ISSUE[f.issue ?? ''] ?? f.issue ?? "iii cloud can't take it"),
  ]
    .filter(Boolean)
    .join(' · ')
}

export type Choice = {
  id: string
  label: ReactNode
  description?: ReactNode
  trailing?: ReactNode
  disabled?: boolean
}

/** One choice of a few, as rows: the list walks with the arrows; Space or Enter picks. Selection stays neutral. */
export function Choices({
  label,
  value,
  items,
  onPick,
}: {
  label: string
  value: string | undefined
  items: Choice[]
  onPick: (id: string) => void
}) {
  return (
    <List role="radiogroup" aria-label={label} className="iii-cloud-setup-choices">
      {items.map((c) => (
        <ListItem
          key={c.id}
          role="radio"
          aria-checked={c.id === value}
          // `data-selected`, not `selected`: a radio has no pressed state.
          data-selected={c.id === value ? '' : undefined}
          disabled={c.disabled}
          leading={c.id === value ? <CircleDot /> : <Circle />}
          label={c.label}
          description={c.description}
          trailing={c.trailing}
          onClick={() => onPick(c.id)}
        />
      ))}
    </List>
  )
}

/** "Live · 9c04e7f", "Failed" or "Not deployed yet": what iii cloud has in an environment. */
export function EnvLive({
  host,
  status,
  envId,
  readable,
}: {
  host: Host
  status: Status
  envId: string
  readable: boolean
}) {
  const { data } = useCloud<DeploymentList>(host, status, envId, readable ? '/deployments' : null)
  const live = liveOf(data?.deployments, data?.next_cursor)
  if (!live) return null
  const word =
    live.label === 'Nothing live yet'
      ? 'Not deployed yet'
      : live.label === 'Last deployment failed'
        ? 'Failed'
        : live.label === 'Live' && live.sha
          ? `Live · ${sha7(live.sha)}`
          : live.label
  return <span className="iii-cloud-desc">{word}</span>
}

/** A row that is open: its label, what it is for, the editor, and Done. */
export function Open({
  label,
  help,
  children,
  onDone,
}: {
  label: string
  help?: string
  children: ReactNode
  onDone: () => void
}) {
  return (
    <div className="iii-cloud-detail-open">
      <div className="iii-cloud-detail-openhead">
        <span className="iii-cloud-setup-label">{label}</span>
        {help ? <span className="iii-cloud-desc">{help}</span> : null}
      </div>
      {children}
      <div className="iii-cloud-row">
        <Button variant="secondary" size="sm" onClick={onDone}>
          Done
        </Button>
        <span className="iii-cloud-desc">Picking one changes nothing in iii cloud. Only the button below does.</span>
      </div>
    </div>
  )
}

/** What happens after the button, in order (Ov16's "What happens next"). */
export function NextSteps({ steps }: { steps: { title: ReactNode; detail: ReactNode }[] }) {
  return (
    <StepList
      size="lg"
      steps={steps.map((s, i) => ({
        key: String(i),
        lead: (
          <span className="iii-cloud-add-dot iii-cloud-add-num" aria-hidden>
            {i + 1}
          </span>
        ),
        ...s,
      }))}
    />
  )
}

/** The sheet's footer band: what the choices add up to and why the button waits, then Back and the one action. */
export function AddFoot({
  what,
  note,
  busy,
  working,
  disabled,
  onBack,
  onGo,
  children,
}: {
  what: string
  note: ReactNode
  busy: boolean
  working: boolean
  disabled: boolean
  /** Kept for the callers: the band is the same on a phone, its text above the buttons. */
  narrow?: boolean
  onBack: () => void
  onGo: () => void
  children: ReactNode
}) {
  return (
    <footer className="iii-cloud-add-foot">
      <span className="iii-cloud-add-foottext" role={working ? 'status' : undefined}>
        <span className="iii-cloud-add-what">{what}</span>
        <span className="iii-cloud-add-whynot">{note}</span>
      </span>
      <span className="iii-cloud-add-footacts">
        <Button variant="ghost" disabled={busy} onClick={onBack}>
          Back
        </Button>
        <Button variant="primary" disabled={disabled || busy} aria-busy={busy || undefined} onClick={onGo}>
          {working ? <Spinner /> : null}
          {children}
        </Button>
      </span>
    </footer>
  )
}
