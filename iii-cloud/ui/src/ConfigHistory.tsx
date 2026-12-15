// Configuration history (Config1, Phone-Config): the versions iii cloud applied to an environment's worker
// settings, newest first, each opening its diff. A Good version can be restored here (a new version with its values,
// asked first, refused while changes wait to be applied); the write is the person's.

import type { Host } from '@iii-dev/console-ui'
import { Badge, Button, Chip, ConfirmDialog, IconButton, Panel, Select, Skeleton } from '@iii-dev/console-ui'
import { ChevronDown, ChevronUp, ExternalLink } from 'lucide-react'
import { useRef, useState } from 'react'
import { useCloud, useDeployments } from './api'
import { clock } from './asked'
import * as cl from './cloud'
import { restoreConfigVersion, useConfigDiff } from './cloudData'
import { envPageUrl, plainMessage, plural } from './model'
import { Dot, NewTabHint, Notice } from './parts'
import type { Route } from './route'
import type { Status } from './types'
import { diffValue } from './WorkerConfig'

/** cloud-v1.yaml: ConfigVersion and ConfigDiff. */
export type ConfigVersion = {
  number: number
  status: 'pending' | 'good' | 'failed'
  deployment_id: string | null
  applied_by: string | null
  applied_at: string
  restarts: string[]
}
export type ConfigChange = { worker: string; key: string; before: unknown; after: unknown }
export type ConfigDiff = { from: number; to: number; changes: ConfigChange[] }

const STATUS = {
  good: { label: 'Good', variant: 'ok', dot: 'ok' },
  failed: { label: 'Failed', variant: 'alert', dot: 'alert' },
  pending: { label: 'Pending', variant: 'warn', dot: 'warn' },
} as const

/** A value as the diff shows it: "not set" for null, text as is, anything else as JSON. */
const shown = (v: unknown) =>
  v === null || v === undefined ? 'not set' : typeof v === 'string' ? v : JSON.stringify(v)

type Ctx = { host: Host; status: Status; envId: string; envName: string; narrow: boolean }

/** What the History tab reads, once, so the tab can wear its count. */
export const useConfigVersions = (host: Host, status: Status, envId: string) =>
  useCloud<{ versions: ConfigVersion[] }>(host, status, envId, '/config/versions')

export function ConfigHistory({
  host,
  status,
  envId,
  envName,
  narrow,
  go,
  list,
  current: applied,
  pending,
  onRestored,
}: Ctx & {
  go: (r: Route) => void
  list: ReturnType<typeof useConfigVersions>
  /** The version `/config` says is current (what Restore expects); null until it is read. */
  current: number | null
  /** Changes wait to be applied on Worker config: Restore waits for them. */
  pending: boolean
  /** A restore landed (or found the config moved): read the config and the versions again. */
  onRestored: () => void
}) {
  const [restoring, setRestoring] = useState<number | null>(null)
  const [said, setSaid] = useState('')
  const deploys = useDeployments(host, status, envId)
  const [opened, setOpened] = useState<number | null | undefined>(undefined)
  const versions = list.data?.versions ?? []
  const console_ = envPageUrl(status, 'config', envName)
  const me = status.connection.user?.id
  // The newest Good version is what the environment runs now.
  const now_ = versions.find((v) => v.status === 'good')
  const current = now_?.number
  const openN = opened === undefined ? versions[0]?.number : opened
  const numberOf = (id: string | null) =>
    id === null
      ? null
      : ([...(deploys.data?.deployments ?? []), ...status.deploys].find((d) => d.id === id)?.number ?? null)
  const ctx: Ctx = { host, status, envId, envName, narrow }
  const production = status.project?.environments.find((e) => e.id === envId)?.production

  const link = (text: string) =>
    console_ ? (
      <a className="iii-cloud-link iii-cloud-hist-ext" href={console_} target="_blank" rel="noreferrer">
        {text}
        <ExternalLink aria-hidden />
        <NewTabHint />
      </a>
    ) : null
  // "v7 is in dev · applied 14:40 by you": what the environment runs now.
  const summary = now_
    ? `v${now_.number} is in ${envName} · applied ${clock(now_.applied_at)}${now_.applied_by === null ? '' : ` by ${now_.applied_by === me ? 'you' : 'a teammate'}`}`
    : null
  const row = (v: ConfigVersion) => {
    const s = STATUS[v.status]
    const isOpen = openN === v.number
    const n = numberOf(v.deployment_id)
    const prefix = `v${v.number}`
    const deploy =
      n === null || v.deployment_id === null ? (
        <span className="iii-cloud-faint">-</span>
      ) : (
        <button
          type="button"
          className="iii-cloud-linkbtn iii-cloud-mono iii-cloud-small"
          aria-label={`Open deployment #${n}`}
          onClick={() => go({ at: 'env', env: envId, deploy: v.deployment_id as string })}
        >
          #{n}
        </button>
      )
    // A version nobody applied by name (applied_by null) says no "by".
    const by = v.applied_by === null ? null : v.applied_by === me ? 'You' : 'a teammate'
    const at = clock(v.applied_at)
    const groups = v.restarts.map((g) => <Chip key={g}>{g}</Chip>)
    const pill = (
      <Badge variant={s.variant}>
        <Dot tone={s.dot} />
        {s.label}
      </Badge>
    )
    const now = v.number === current
    const restore =
      v.status === 'good' && !now ? (
        <Button
          variant="secondary"
          aria-label={`Restore ${prefix}`}
          disabled={pending || applied === null}
          title={pending ? 'Apply or discard the changes on Worker config first' : undefined}
          onClick={() => {
            setSaid('')
            setRestoring(v.number)
          }}
        >
          Restore
        </Button>
      ) : null
    const toggle = (
      <IconButton
        label={`${isOpen ? 'Hide' : 'Show'} what ${prefix} changed`}
        variant="ghost"
        aria-expanded={isOpen}
        onClick={() => setOpened(isOpen ? null : v.number)}
      >
        {isOpen ? <ChevronUp /> : <ChevronDown />}
      </IconButton>
    )
    const next = versions[versions.findIndex((x) => x.number === v.number) + 1]
    const diff = isOpen ? <Diff c={ctx} v={v} before={next?.number ?? null} versions={versions} /> : null
    if (narrow)
      return (
        <Panel key={v.number} className="iii-cloud-panel iii-cloud-hist-card" aria-label={prefix}>
          <span className="iii-cloud-hist-line">
            <span className="iii-cloud-mono iii-cloud-hist-num">{prefix}</span>
            {pill}
            <span className="iii-cloud-grow" />
            {now ? <span className="iii-cloud-desc">Now in {envName}</span> : null}
            {toggle}
          </span>
          <span className="iii-cloud-desc iii-cloud-hist-meta">
            {deploy} · {by ? `${by} · ` : ''}
            {at}
            {groups.length ? <> · restarted {groups}</> : null}
          </span>
          {diff}
          {restore}
        </Panel>
      )
    return (
      // biome-ignore lint/a11y/useSemanticElements: <fieldset> would add its own border, padding and min-width
      <div key={v.number} data-open={isOpen || undefined} aria-label={prefix} role="group">
        <div className="iii-cloud-vrow">
          <span className="iii-cloud-mono iii-cloud-hist-num">{prefix}</span>
          {pill}
          {deploy}
          <span>{by}</span>
          <span className="iii-cloud-desc">{at}</span>
          <span className="iii-cloud-hist-groups">{groups}</span>
          <span className="iii-cloud-hist-end">
            {now ? <span className="iii-cloud-desc">Now in {envName}</span> : restore}
            {toggle}
          </span>
        </div>
        {diff}
      </div>
    )
  }

  if (list.error)
    return (
      <Notice
        variant="warn"
        headline="Couldn't read the configuration history from iii cloud"
        detail={plainMessage(list.error)}
        action={
          <button type="button" className="iii-cloud-linkbtn" onClick={list.refetch}>
            Retry
          </button>
        }
      />
    )

  const body = !list.data ? (
    <Skeleton className="iii-cloud-set-skel" />
  ) : versions.length === 0 ? (
    <p className="iii-cloud-desc iii-cloud-hist-foot">
      No configuration change yet: {envName} runs its compose file's settings.
    </p>
  ) : null

  return (
    <cl.Panel
      title="Configuration history"
      role="region"
      aria-label="Configuration history"
      end={link('In iii cloud')}
      flush
    >
      {summary ? <p className="iii-cloud-desc iii-cloud-hist-foot">{summary}</p> : null}
      {said ? (
        <p className="iii-cloud-desc iii-cloud-hist-foot" role="status">
          {said}
        </p>
      ) : null}
      {restoring !== null && applied !== null ? (
        <RestoreDialog
          c={ctx}
          version={restoring}
          current={applied}
          onClose={() => setRestoring(null)}
          onDone={(m) => {
            setSaid(m)
            onRestored()
          }}
        />
      ) : null}
      {body ??
        (narrow ? (
          <div className="iii-cloud-hist">
            {versions.map(row)}
            <p className="iii-cloud-desc iii-cloud-set-note">
              {pending
                ? 'Restore waits until the changes on Worker config are applied or discarded.'
                : "Restoring applies a Good version's values again as a new version."}
            </p>
          </div>
        ) : (
          <div className="iii-cloud-hist">
            <div className="iii-cloud-vrow iii-cloud-vhead" aria-hidden>
              <span>Version</span>
              <span>Status</span>
              <span>Deploy</span>
              <span>Applied by</span>
              <span>When</span>
              <span>Restarted</span>
              <span />
            </div>
            {versions.map(row)}
            <p className="iii-cloud-desc iii-cloud-hist-foot">
              {pending
                ? 'Restore waits until the changes on Worker config are applied or discarded.'
                : `Restoring a Good version applies its values again as a new version${production ? `; ${envName} needs an Owner or Admin` : ''}.`}{' '}
              A failed version can't be restored.
            </p>
          </div>
        ))}
    </cl.Panel>
  )
}

/**
 * "Restore v3": what changes against the current values and when it applies, asked before the write. The write
 * expects the version that was read; a 409 says the config moved, and the dialog stays with that to read again.
 */
function RestoreDialog({
  c,
  version,
  current,
  onClose,
  onDone,
}: {
  c: Ctx
  version: number
  current: number
  onClose: () => void
  onDone: (said: string) => void
}) {
  // The diff of that version against the current one: what restoring changes.
  const diff = useConfigDiff(c.host, c.status, c.envId, version, current)
  const changes = diff.data?.changes ?? []
  const key = useRef(crypto.randomUUID())
  return (
    <ConfirmDialog
      open
      onOpenChange={(o) => (o ? undefined : onClose())}
      title={`Restore v${version} in ${c.envName}`}
      description={
        <>
          Applies the values of v{version} as a new version, v{current + 1}, on top of v{current}. Nothing is deleted
          from history. It applies on the next deployment.{' '}
          {diff.error
            ? `Couldn't read what it changes: ${plainMessage(diff.error)}`
            : !diff.data
              ? 'Reading what it changes…'
              : changes.length === 0
                ? `v${version} has the same values as v${current}: nothing changes.`
                : `${plural(changes.length, 'field')} change: ${changes.map((x) => `${x.worker}.${x.key} ${shown(diffValue(x.key, x.before))} → ${shown(diffValue(x.key, x.after))}`).join(' · ')}.`}
        </>
      }
      confirmLabel={`Restore v${version}`}
      busyLabel="Restoring…"
      onConfirm={async () => {
        try {
          const made = await restoreConfigVersion(c.host, c.status, c.envId, version, current, key.current)
          onDone(`Restored v${version} as v${made.number}. It applies on the next deployment.`)
        } catch (err) {
          if ((err as { status?: number }).status !== 409) throw err
          key.current = crypto.randomUUID()
          onDone('')
          throw new Error(
            `The config moved: someone applied a new version after v${current}. It was read again; open Restore once more.`,
          )
        }
      }}
    />
  )
}

/** What one version changed, worker by worker, against the one before or another version (`?against`). */
function Diff({
  c,
  v,
  before,
  versions,
}: {
  c: Ctx
  v: ConfigVersion
  before: number | null
  versions: ConfigVersion[]
}) {
  const [against, setAgainst] = useState('')
  const diff = useCloud<ConfigDiff>(
    c.host,
    c.status,
    c.envId,
    `/config/versions/${v.number}/diff${against ? `?against=${against}` : ''}`,
  )
  const options = [
    { value: '', label: before === null ? 'the start' : `v${before}, the one before` },
    ...versions
      .filter((x) => x.number !== v.number && x.number !== before)
      .map((x) => ({
        value: String(x.number),
        label: `v${x.number}`,
      })),
  ]
  const changes = diff.data?.changes ?? []
  const workers = [...new Set(changes.map((x) => x.worker))]
  return (
    <div className="iii-cloud-vdiff">
      <div className="iii-cloud-hist-line">
        <span className="iii-cloud-desc">{c.narrow ? 'Against' : `What v${v.number} changed, against`}</span>
        <Select aria-label={`Compare v${v.number} against`} value={against} options={options} onChange={setAgainst} />
        <span className="iii-cloud-grow" />
        {diff.data ? (
          <span className="iii-cloud-desc">
            {changes.length === 0
              ? 'No changes'
              : `${plural(changes.length, 'change')} in ${plural(workers.length, 'worker')}`}
          </span>
        ) : null}
      </div>
      {diff.error ? (
        <Notice
          variant="warn"
          headline={`Couldn't read what v${v.number} changed`}
          detail={plainMessage(diff.error)}
          action={
            <button type="button" className="iii-cloud-linkbtn" onClick={diff.refetch}>
              Retry
            </button>
          }
        />
      ) : !diff.data ? (
        <Skeleton className="iii-cloud-set-skel" />
      ) : (
        workers.map((w) => (
          // biome-ignore lint/a11y/useSemanticElements: <fieldset> would add its own border, padding and min-width
          <div key={w} className="iii-cloud-dtab" role="group" aria-label={w}>
            <div className="iii-cloud-dwk">{w}</div>
            {changes
              .filter((x) => x.worker === w)
              .map((x) => (
                <div key={x.key} className="iii-cloud-dline">
                  <span className="iii-cloud-mono">{x.key}</span>
                  <span className="iii-cloud-dval" data-side="before" data-unset={x.before == null || undefined}>
                    {shown(diffValue(x.key, x.before))}
                  </span>
                  <span className="iii-cloud-faint" aria-hidden>
                    →
                  </span>
                  <span
                    className="iii-cloud-dval iii-cloud-mono"
                    data-side="after"
                    data-unset={x.after == null || undefined}
                  >
                    {shown(diffValue(x.key, x.after))}
                  </span>
                </div>
              ))}
          </div>
        ))
      )}
    </div>
  )
}
