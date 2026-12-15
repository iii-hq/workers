// The Resources tab (the console's Resources page): what iii cloud made for the environment, grouped as it runs
// (managed Postgres by server, database and schema; the rest by kind), each row with its state, who reads it and a peek:
// Connect (the names the workers read, never a password: the temporary-credential route is the browser session's and
// is not called here), Latest reading, Data. The changes are the person's, each behind a confirmation, through
// `cloudData.ts`: Rotate credentials, Force revoke, + Schema, Bind, Detach. An external resource shows how the app
// reaches it and has no action.

import type { Host } from '@iii-dev/console-ui'
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  EmptyState,
  Eyebrow,
  Input,
} from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import { Box, ChevronDown, Database as DbIcon, Inbox, Plus, RotateCw, Server as ServerIcon, Zap } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { useCloud } from './api'
import { ReadError, SkelRows } from './CloudBits'
import * as cl from './cloud'
import {
  addSchema,
  bindResource,
  detachResource,
  type RotateOptions,
  rotateCredentials,
  useResources,
} from './cloudData'
import { dialogWriteKey, LOCKED_WHY, settleWriteKey, useLocked } from './hub'
import { ago, plainMessage, projectName, workerError } from './model'
import { ErrorPanel, Mono } from './parts'
import {
  ALIAS,
  anchorOf,
  type Connection,
  canForce,
  connectionNames,
  type Database,
  databasesOf,
  dataOf,
  engineOf,
  FILTERS,
  type Filter,
  inventory,
  KIND_GROUPS,
  KIND_NAME,
  POSTGRES_OWN,
  readable,
  readingOf,
  rotationWords,
  type Server,
  serversOf,
  shareOf,
  size,
  stateOf,
  viaOf,
} from './resourceModel'
import type { CloudResource, PlanReview, ResourceKind, Status, WorkerError } from './types'

const KIND_ICON = { database: DbIcon, storage: Box, queue: Inbox, state: Zap } as const
const SERVER = {
  shared: ['Shared server', "iii cloud's Postgres · shared capacity, maintenance, failover and recovery"],
  dedicated: ['Dedicated cluster', "the project's own Postgres cluster · its own compute and storage"],
} as const

type Ask =
  | { type: 'rotate'; resource: CloudResource; connection?: Connection }
  | { type: 'force'; resource: CloudResource }
  | { type: 'schema'; database: Database }
  | { type: 'bind'; resource: CloudResource }
  | { type: 'detach'; resource: CloudResource; alias: string }

/** The Resources place of an environment. */
export function ResourcesPlace({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const read = useResources(host, status, envId)
  const [filter, setFilter] = useState<Filter>('all')
  // `undefined` until the person opens or closes a row: then the first one is open, as the console has it.
  const [open, setOpen] = useState<string | null>()
  const [ask, setAsk] = useState<Ask | null>(null)
  const locked = useLocked(host, status)
  const env = status.project?.environments.find((e) => e.id === envId)?.name ?? 'this environment'
  const envName = (id: string) => status.project?.environments.find((e) => e.id === id)?.name ?? 'another environment'
  const head = (sub?: ReactNode) => (
    <cl.PageHead eyebrow={[projectName(status), env].filter(Boolean).join(' · ')} title="Resources" sub={sub} />
  )
  const list = read.data?.resources
  if (!list)
    return (
      <div className="cl-ov rs">
        {head()}
        {read.error ? (
          <ReadError
            headline="iii cloud didn't answer"
            detail={`${plainMessage(read.error)} The resources of ${env} are not shown until it does.`}
            retry={read.refetch}
          />
        ) : (
          <cl.Panel title="Resources" role="region" aria-label="Reading the resources" flush>
            <SkelRows rows={4} />
          </cl.Panel>
        )}
      </div>
    )
  if (list.length === 0)
    return (
      <div className="cl-ov rs">
        {head()}
        <EmptyState
          title={`No resources in ${env} yet`}
          description="A deployment's plan creates the ones your workers need: a database, a bucket, a queue or a cache."
        />
      </div>
    )

  // A managed Postgres is one database however many aliases it holds: the filters count resources.
  const { databases, rest } = databasesOf(list, envId)
  const resources = [...databases.map((d) => d.resource), ...rest]
  const filters = FILTERS.map((f) => ({ ...f, count: resources.filter(f.keep).length })).filter(
    (f) => f.value === 'all' || f.count > 0,
  )
  const current = filters.find((f) => f.value === filter) ?? filters[0]
  const servers = serversOf(databases.filter((d) => current.keep(d.resource)))
  const shown = rest.filter(current.keep)
  const first = serversOf(databases)[0]?.databases[0]?.resource ?? rest[0]
  const opened = open === undefined ? first.id : open
  const toggle = (id: string) => setOpen(opened === id ? null : id)
  const peek = (r: CloudResource, d?: Database) => (
    <Peek
      resource={r}
      database={d}
      envId={envId}
      envName={envName}
      locked={locked}
      onAsk={setAsk}
      deployNumber={(id) => status.deploys.find((x) => x.id === id)?.number}
    />
  )
  const done = () => {
    setAsk(null)
    read.refetch()
  }
  // The dialog shows the resource as the list has it now, never the snapshot from when it opened.
  const fresh = (r: CloudResource) => list.find((x) => x.id === r.id) ?? r
  const live: Ask | null = !ask ? null : ask.type === 'schema' ? ask : { ...ask, resource: fresh(ask.resource) }

  return (
    <div className="cl-ov rs">
      {head(inventory(serversOf(databases), databases, rest))}
      <cl.FilterTabs
        label="Filter resources"
        variant="line"
        value={current.value}
        onChange={setFilter}
        options={filters.map((f) => ({
          value: f.value,
          label: f.label,
          count: f.count,
          tone: f.value === 'attention' ? ('warn' as const) : undefined,
        }))}
      />
      {servers.map((s) => (
        <ServerPanel key={s.tier} server={s} opened={opened} toggle={toggle} peek={peek} />
      ))}
      {KIND_GROUPS.map(({ kind, title }) => {
        const rows = shown.filter((r) => r.kind === kind)
        if (rows.length === 0) return null
        return (
          <cl.Panel key={kind} title={title} count={rows.length} flush aria-label={`${title} in ${env}`} role="region">
            <Heads cols={['Resource', 'State', 'Latest reading', 'Read by', 'Data']} />
            <ul className="rs-list">
              {rows.map((r) => (
                <li key={r.id} className="rs-item" data-resource={r.alias} data-open={opened === r.id ? '' : undefined}>
                  <button
                    type="button"
                    className="rs-sum"
                    data-cols="rest"
                    aria-expanded={opened === r.id}
                    onClick={() => toggle(r.id)}
                  >
                    <RestSummary r={r} others={otherEnvs(r, envId).map(envName)} />
                  </button>
                  {opened === r.id ? peek(r) : null}
                </li>
              ))}
            </ul>
          </cl.Panel>
        )
      })}
      <p className="rs-foot">Removing a worker never deletes data. Deleted resources keep their data 7 days.</p>
      {live ? (
        <AskDialog
          ask={live}
          host={host}
          status={status}
          envId={envId}
          envName={env}
          envNames={envName}
          locked={locked}
          onClose={() => setAsk(null)}
          onDone={done}
          onRefused={read.refetch}
          deployNumber={(id) => status.deploys.find((x) => x.id === id)?.number}
        />
      ) : null}
    </div>
  )
}

/** The other environments (ids) that bind this resource. */
const otherEnvs = (r: CloudResource, envId: string) => [
  ...new Set((r.bindings ?? []).filter((b) => b.environment_id !== envId).map((b) => b.environment_id)),
]

function Heads({ cols }: { cols: string[] }) {
  return (
    <div className="rs-head" data-cols={cols.length === 5 ? 'rest' : 'db'} aria-hidden>
      {cols.map((c) => (
        <Eyebrow key={c}>{c}</Eyebrow>
      ))}
      <span />
    </div>
  )
}

function Cell({ label, children }: { label: string; children: ReactNode }) {
  return (
    <span className="rs-cell" data-label={label}>
      <span className="rs-cell-label">
        <Eyebrow>{label}</Eyebrow>
      </span>
      <span className="rs-cell-body">{children}</span>
    </span>
  )
}

const State = ({ r }: { r: CloudResource }) => {
  const [tone, word] = stateOf(r)
  return (
    <span className="rs-state">
      <cl.Dot tone={tone} />
      {word}
    </span>
  )
}

function RestSummary({ r, others }: { r: CloudResource; others: string[] }) {
  const Icon = KIND_ICON[r.kind]
  const reading = readingOf(r)
  const via = viaOf(r)
  return (
    <>
      <span className="rs-name">
        <span className="rs-tile" aria-hidden>
          <Icon size={16} />
        </span>
        <span className="rs-name-text">
          <span>
            <span className="rs-alias">{r.alias}</span> <span className="rs-kind">{KIND_NAME[r.kind]}</span>
          </span>
          <span className="rs-sub">{engineOf(r)}</span>
        </span>
      </span>
      <Cell label="State">
        <State r={r} />
      </Cell>
      <Cell label="Reading">
        <span className="rs-reading" data-warn={reading.warn ? '' : undefined}>
          {reading.main}
          {reading.side ? <span className="rs-side">{reading.side}</span> : null}
        </span>
      </Cell>
      <Cell label="Read by">
        <span className="rs-chips">
          {r.used_by.length > 0 ? (
            r.used_by.map((w) => <cl.Chip key={w}>{w}</cl.Chip>)
          ) : (
            <span className="rs-sub">
              {r.status === 'planned'
                ? 'after it is created'
                : r.status === 'unused'
                  ? (r.bindings ?? []).length > 0
                    ? 'from the next deployment'
                    : 'no environment uses it'
                  : 'no worker'}
            </span>
          )}
          {via ? <span className="rs-sub rs-via">{via}</span> : null}
        </span>
      </Cell>
      <Cell label="Data">
        <span className="rs-data">{dataOf(r, others)}</span>
      </Cell>
      <ChevronDown size={16} className="rs-chev" aria-hidden />
    </>
  )
}

function ServerPanel({
  server,
  opened,
  toggle,
  peek,
}: {
  server: Server
  opened: string | null
  toggle: (id: string) => void
  peek: (r: CloudResource, d?: Database) => ReactNode
}) {
  const [name, about] = SERVER[server.tier]
  const read = server.databases.flatMap((d) => (readable(d.resource) && d.resource.reading ? [d.resource.reading] : []))
  const total = read.length
    ? `${size(read.reduce((n, g) => n + g.bytes, 0))} · ${read.reduce((n, g) => n + (g.connections ?? 0), 0)} connections open`
    : undefined
  return (
    <cl.Panel
      title={`Postgres · ${name}`}
      count={server.databases.length}
      flush
      aria-label={`Postgres · ${name}`}
      role="region"
      end={total ? <span className="rs-sub">{total}</span> : undefined}
    >
      <p className="rs-about">
        <ServerIcon size={16} aria-hidden />
        {about}
      </p>
      <Heads cols={['Database · schema', 'Connections · who reads them', 'Size', 'Login']} />
      <ul className="rs-list" aria-label={`Databases on the ${name}`}>
        {server.databases.map((d) => {
          const r = d.resource
          const read = readable(r) && r.reading ? r.reading : undefined
          const busiest = read?.busiest_login
          const share = read ? shareOf(read) : undefined
          const logins = new Set(d.connections.map((c) => c.credential)).size
          const [tone] = stateOf(r)
          return (
            <li
              key={r.id}
              className="rs-item"
              data-resource={r.alias}
              data-database={d.name}
              data-open={opened === r.id ? '' : undefined}
            >
              <button
                type="button"
                className="rs-sum"
                data-cols="db"
                aria-expanded={opened === r.id}
                onClick={() => toggle(r.id)}
              >
                <span className="rs-name">
                  <span className="rs-tile" aria-hidden>
                    <DbIcon size={16} />
                  </span>
                  <span className="rs-name-text">
                    <span>
                      <span className="rs-alias">{d.name}</span>{' '}
                      <span className="rs-kind">
                        database · {d.schemas.length} {d.schemas.length === 1 ? 'schema' : 'schemas'}
                      </span>
                    </span>
                    <span className="rs-state">
                      <cl.Dot tone={tone} />
                      {stateOf(r)[1]}
                    </span>
                  </span>
                </span>
                <Cell label="Connections">
                  <span className="rs-sub rs-ink">
                    {d.connections.length === 0
                      ? (r.bindings ?? []).length > 0
                        ? 'from the next deployment'
                        : 'no environment uses it'
                      : `${d.connections.length} ${d.connections.length === 1 ? 'connection' : 'connections'}`}
                    {d.connections.length > 1 && r.used_by.length > 0 ? ` · read by ${r.used_by.join(', ')}` : ''}
                  </span>
                </Cell>
                <Cell label="Size">
                  <span className="rs-reading">{read ? size(read.bytes) : '—'}</span>
                </Cell>
                <Cell label="Login">
                  <span className="rs-login" data-warn={(share ?? 0) >= 80 ? '' : undefined}>
                    {logins ? `${logins} ${logins === 1 ? 'login' : 'logins'}` : 'no login'}
                    {busiest ? (
                      <span className="rs-side">{`${busiest.connections} of ${busiest.limit} connections`}</span>
                    ) : null}
                  </span>
                </Cell>
                <ChevronDown size={16} className="rs-chev" aria-hidden />
              </button>
              <ul className="rs-schemas" aria-label={`Schemas of ${d.name}`}>
                {d.schemas.map((s) => (
                  <li key={s.name} className="rs-schema" data-schema={s.name}>
                    <span className="rs-schema-name">
                      <span className="rs-sub">schema</span> <span className="rs-alias">{s.name}</span>
                    </span>
                    <span className="rs-chips">
                      {s.connections.length > 0 ? (
                        s.connections.map((c) => (
                          <cl.Chip key={c.alias}>
                            {c.alias}
                            {d.connections.length === 1 && r.used_by.length > 0 ? ` ${r.used_by.join(', ')}` : ''}
                          </cl.Chip>
                        ))
                      ) : (
                        <span className="rs-sub">no connection</span>
                      )}
                    </span>
                    <span className="rs-reading">{s.bytes !== undefined ? size(s.bytes) : '—'}</span>
                    <span className="rs-sub rs-ink">{loginWords(s.connections, s.name)}</span>
                  </li>
                ))}
              </ul>
              {opened === r.id ? peek(r, d) : null}
            </li>
          )
        })}
      </ul>
    </cl.Panel>
  )
}

const PRESET = { owner: 'Owner', read_write: 'Read and write', read_only: 'Read only' } as const
function loginWords(cs: Connection[], schema: string): string {
  if (cs.length === 0) return '—'
  const shared = cs.length > 1 ? ` · shared by ${cs.length}` : ''
  if (schema !== 'public') return `Own login · owns ${schema}${shared}`
  return `${[...new Set(cs.flatMap((c) => (c.preset ? [PRESET[c.preset]] : [])))].join(', ') || 'Login'}${shared}`
}

// ---- the peek -----------------------------------------------------------------------------------------------------

function Peek({
  resource: r,
  database: d,
  envId,
  envName,
  locked,
  onAsk,
  deployNumber,
}: {
  resource: CloudResource
  database?: Database
  envId: string
  envName: (id: string) => string
  locked: boolean
  onAsk: (a: Ask) => void
  deployNumber: (id: string) => number | undefined
}) {
  const external = r.mode === 'external'
  const names = connectionNames(r.kind, r.alias)
  const others = otherEnvs(r, envId).map(envName)
  const g = readable(r) ? r.reading : undefined
  const gone = r.status === 'deleting' || r.status === 'deleted'
  const own = (r.bindings ?? []).filter((b) => b.environment_id === envId)
  const rotation = r.rotation && r.rotation.state !== 'done' ? r.rotation : null
  const rotating = r.kind === 'database' ? rotation !== null : r.credentials?.rotating === true
  const connections = d?.connections ?? []
  const anchor = d ? anchorOf(d) : undefined
  const why = locked ? LOCKED_WHY : undefined
  const rotateWhy =
    why ?? (rotating ? 'A rotation is under way. The old login stays valid while it is in use.' : undefined)
  return (
    <>
      <cl.PeekColumns>
        <cl.PeekColumn label={external ? 'Connection' : 'Connect'}>
          {external ? (
            <>
              <cl.Facts>
                {r.connection.map((c) => (
                  <cl.Fact
                    key={c.name}
                    label={c.source === 'manifest' ? 'Declared in the compose file' : 'Set in iii cloud'}
                  >
                    <Mono>{c.name}</Mono> {c.status === 'set' ? 'set' : c.required === false ? 'optional' : 'missing'}
                  </cl.Fact>
                ))}
              </cl.Facts>
              <p className="rs-note">
                Your own {KIND_NAME[r.kind]}: the workers reach it through these values, set in Secrets & variables. iii
                cloud does not run it, read it or back it up.
              </p>
            </>
          ) : (
            <>
              <cl.Facts>
                {r.kind === 'database' ? (
                  <cl.Fact label="Database">
                    <Mono>{d?.name ?? r.alias}</Mono>
                  </cl.Fact>
                ) : null}
                <cl.Fact label="Workers read">
                  <span className="rs-names">
                    {names.map((n) => (
                      <CopyLine key={n} text={n} />
                    ))}
                  </span>
                </cl.Fact>
                {connections.map((c) => (
                  <cl.Fact key={c.alias} label={`Login of ${c.alias}`}>
                    {c.preset ? PRESET[c.preset] : 'Login'}
                    {c.schema === 'public' ? '' : ` · schema ${c.schema}`}
                  </cl.Fact>
                ))}
                {r.credentials ? (
                  <cl.Fact label="Credentials">
                    {r.rotation && r.rotation.state !== 'done'
                      ? rotationWords(r.rotation)
                      : r.credentials.rotating
                        ? 'Rotating'
                        : r.credentials.rotated_at
                          ? `Rotated ${ago(r.credentials.rotated_at)}`
                          : 'Never rotated'}
                  </cl.Fact>
                ) : null}
              </cl.Facts>
              {rotation && rotation.affected_deployment_ids.length > 0 ? (
                <p className="rs-note">
                  Releases that may still use the old login:{' '}
                  {rotation.affected_deployment_ids.map((id) => ref(id, deployNumber)).join(', ')}.
                </p>
              ) : null}
            </>
          )}
        </cl.PeekColumn>
        {g ? (
          <cl.PeekColumn label="Latest reading">
            <cl.Facts>
              <cl.Fact label="Stored">{size(g.bytes)}</cl.Fact>
              {r.kind === 'database' && g.busiest_login ? (
                <cl.Fact label="Busiest login">
                  {`${g.busiest_login.connections} of ${g.busiest_login.limit} connections`}
                  {(shareOf(g) ?? 0) >= 80 ? <cl.Stamp tone="warn">near the limit</cl.Stamp> : null}
                </cl.Fact>
              ) : null}
              {r.kind === 'database' ? (
                <cl.Fact label="Sessions">{g.connections ? `${g.connections} open` : 'none open'}</cl.Fact>
              ) : null}
              {r.kind === 'queue' ? (
                <>
                  <cl.Fact label="Ready">{g.messages_ready ?? 0}</cl.Fact>
                  <cl.Fact label="Unacked">{g.messages_unacknowledged ?? 0}</cl.Fact>
                </>
              ) : null}
              {r.kind === 'storage' && g.objects != null ? <cl.Fact label="Objects">{g.objects}</cl.Fact> : null}
              <cl.Fact label="Read">{ago(g.read_at)}</cl.Fact>
            </cl.Facts>
          </cl.PeekColumn>
        ) : null}
        <cl.PeekColumn label="Data">
          <cl.Facts>
            {r.kind === 'database' && !external ? (
              <cl.Fact label="Tier">{r.tier === 'dedicated' ? 'Dedicated' : 'Shared'}</cl.Fact>
            ) : null}
            {r.size ? <cl.Fact label="Plan">{r.size}</cl.Fact> : null}
            {others.length ? <cl.Fact label="Shared with">{others.join(', ')}</cl.Fact> : null}
            {r.backup_retention_days !== null && r.kind !== 'database' ? (
              <cl.Fact label="Backup">
                {`daily · kept ${r.backup_retention_days} days`}
                {r.snapshot?.last_at ? ` · last ${ago(r.snapshot.last_at)}` : ''}
              </cl.Fact>
            ) : null}
            {r.kind === 'storage' && !external ? (
              <cl.Fact label="CORS">
                {r.cors_origins === null
                  ? "this environment's address"
                  : r.cors_origins.length
                    ? r.cors_origins.join(', ')
                    : 'no rule'}
              </cl.Fact>
            ) : null}
            <cl.Fact label="Kept">{dataOf(r, others)}</cl.Fact>
            <cl.Fact label="Created">{ago(r.created_at)}</cl.Fact>
          </cl.Facts>
        </cl.PeekColumn>
      </cl.PeekColumns>
      {external || gone || r.status === 'planned' ? null : (
        <cl.PeekActions>
          {connections.length > 1
            ? connections.map((c) => (
                <Button
                  key={c.alias}
                  variant="secondary"
                  size="sm"
                  disabled={!!rotateWhy}
                  title={rotateWhy}
                  onClick={() => onAsk({ type: 'rotate', resource: r, connection: c })}
                >
                  <RotateCw size={16} aria-hidden />
                  {`Rotate ${c.alias}'s login`}
                </Button>
              ))
            : (r.kind !== 'database' ? r.credentials : connections.length > 0) && (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={!!rotateWhy}
                  title={rotateWhy}
                  onClick={() => onAsk({ type: 'rotate', resource: r, connection: connections[0] })}
                >
                  <RotateCw size={16} aria-hidden />
                  Rotate credentials
                </Button>
              )}
          {canForce(r) ? (
            <Button
              variant="secondary"
              size="sm"
              disabled={!!why}
              title={why}
              onClick={() => onAsk({ type: 'force', resource: r })}
            >
              Force revoke the old login
            </Button>
          ) : null}
          {d && anchor ? (
            <Button
              variant="secondary"
              size="sm"
              disabled={!!why}
              title={why}
              onClick={() => onAsk({ type: 'schema', database: d })}
            >
              <Plus size={16} aria-hidden />
              Schema
            </Button>
          ) : null}
          {r.status === 'unused' && (r.kind === 'database' || r.kind === 'storage') ? (
            <Button
              variant="secondary"
              size="sm"
              disabled={!!why}
              title={why}
              onClick={() => onAsk({ type: 'bind', resource: r })}
            >
              Bind an alias
            </Button>
          ) : null}
          {own.map((b) => (
            <Button
              key={b.alias}
              variant="secondary"
              size="sm"
              disabled={!!why}
              title={why}
              onClick={() => onAsk({ type: 'detach', resource: r, alias: b.alias })}
            >
              {`Detach ${b.alias}`}
            </Button>
          ))}
        </cl.PeekActions>
      )}
    </>
  )
}

/** A name the workers read, on the code ground with its Copy. */
function CopyLine({ text }: { text: string }) {
  const copy = useCopyFlash(text, 3000)
  return (
    <span className="rs-copyline">
      <cl.CodeLine>{text}</cl.CodeLine>
      <Button size="sm" variant="ghost" aria-label={`Copy ${text}`} onClick={copy.copy}>
        {copy.state === 'copied' ? 'Copied' : 'Copy'}
      </Button>
    </span>
  )
}

const ref = (id: string, number: (id: string) => number | undefined) => {
  const n = number(id)
  return n ? `#${n}` : id.slice(0, 8)
}

// ---- the confirmations --------------------------------------------------------------------------------------------

/** A dialog that asks first and runs one write: the refusal stays in it, the key stays until the answer is definitive. */
function Confirm({
  title,
  description,
  confirm,
  disabled,
  writeKey,
  run,
  onClose,
  onDone,
  onRefused,
  locked,
  children,
}: {
  title: string
  description: string
  confirm: string
  disabled?: boolean
  writeKey: [string, string]
  run: (key: string) => Promise<unknown>
  onClose: () => void
  onDone: () => void
  /** The write was refused: what it was asked from may have moved, so the page reads it again. */
  onRefused?: () => void
  locked: boolean
  children?: ReactNode
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<WorkerError | null>(null)
  const go = async () => {
    setBusy(true)
    setError(null)
    try {
      await run(dialogWriteKey(...writeKey))
      settleWriteKey(...writeKey)
      onDone()
    } catch (err) {
      settleWriteKey(...writeKey, err)
      setError(workerError(err, errorCode(err), errorMessage(err)))
      onRefused?.()
    } finally {
      setBusy(false)
    }
  }
  return (
    <Dialog open onOpenChange={(o) => (o || busy ? undefined : onClose())}>
      <DialogContent className="iii-cloud-rb rs-dialog" showCloseButton={false}>
        <div className="iii-cloud-rb-head">
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </div>
        <div className="rs-dialog-body">{children}</div>
        {error ? (
          <div className="iii-cloud-rb-pad">
            <ErrorPanel error={error} />
          </div>
        ) : null}
        <div className="iii-cloud-rb-foot">
          <span className="iii-cloud-desc iii-cloud-rb-only">Only you can confirm this. Your agent can't.</span>
          {locked ? (
            <span className="iii-cloud-desc" role="status">
              {LOCKED_WHY}
            </span>
          ) : null}
          <Button variant="secondary" disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" disabled={busy || locked || disabled} onClick={() => void go()}>
            {confirm}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}

const Bullets = ({ items }: { items: ReactNode[] }) => (
  <ul className="rs-bullets">
    {items.map((i, n) => (
      <li key={n}>{i}</li>
    ))}
  </ul>
)

function AskDialog({
  ask,
  host,
  status,
  envId,
  envName,
  envNames,
  locked,
  onClose,
  onDone,
  onRefused,
  deployNumber,
}: {
  ask: Ask
  host: Host
  status: Status
  envId: string
  envName: string
  envNames: (id: string) => string
  locked: boolean
  onClose: () => void
  onDone: () => void
  onRefused: () => void
  deployNumber: (id: string) => number | undefined
}) {
  const common = { onClose, onDone, onRefused, locked }
  if (ask.type === 'rotate') {
    const r = ask.resource
    const c = ask.connection
    // Who shares this login in other environments: they are redeployed too.
    const sharing = c
      ? [
          ...new Set(
            (r.bindings ?? [])
              .filter((b) => b.credential_id === c.credential && b.environment_id !== envId)
              .map((b) => envNames(b.environment_id)),
          ),
        ]
      : []
    const options: RotateOptions | undefined = c ? { credential_id: c.credential } : undefined
    return (
      <Confirm
        {...common}
        title={`Rotate ${c ? `${c.alias}'s login` : `${r.alias} credentials`} in ${envName}?`}
        description="iii cloud creates a new password and delivers it to the workers."
        confirm="Rotate credentials"
        writeKey={['rotate', `${r.id}:${c?.credential ?? ''}`]}
        run={(key) => rotateCredentials(host, status, envId, r.id, options, key)}
      >
        <Bullets
          items={[
            r.used_by.length
              ? `Restarts with the new password: ${r.used_by.join(', ')}. Every running environment that uses it is redeployed now, at the commit it runs.`
              : 'Every running environment that uses it is redeployed now, at the commit it runs.',
            ...(sharing.length
              ? [`This login is shared: ${sharing.join(', ')} ${sharing.length > 1 ? 'are' : 'is'} redeployed too.`]
              : []),
            ...(c && (r.credential_options ?? []).length > 1
              ? [`Only this login changes: the other connections of ${r.alias} keep theirs.`]
              : []),
            'The old password keeps working for at least 10 minutes, and until every environment is ready with the new one and its previous releases are removed.',
            "If an environment can't take the new password, the old one keeps working until it can: it never stops on a timer alone.",
          ]}
        />
      </Confirm>
    )
  }
  if (ask.type === 'force') {
    const r = ask.resource
    const rot = r.rotation
    const ids = rot?.affected_deployment_ids ?? []
    return (
      <Confirm
        {...common}
        title={`Force revoke the old login of ${r.alias}?`}
        description="The new login is delivered, but something still holds the old one. Force revoke ends it now."
        confirm="Force revoke"
        disabled={!rot}
        writeKey={['force', `${r.id}:${rot?.credential_id ?? ''}`]}
        run={(key) =>
          rotateCredentials(
            host,
            status,
            envId,
            r.id,
            { credential_id: rot?.credential_id, force: true, confirm_impact: true, affected_deployment_ids: ids },
            key,
          )
        }
      >
        <Bullets
          items={[
            ids.length
              ? `Releases that stop working until they redeploy: ${ids.map((id) => ref(id, deployNumber)).join(', ')}.`
              : 'No release still holds it.',
            'This is the exact list iii cloud reports now. If it changed, the answer is a refusal and this list updates.',
          ]}
        />
      </Confirm>
    )
  }
  if (ask.type === 'detach') {
    const r = ask.resource
    return (
      <Confirm
        {...common}
        title={`Detach ${ask.alias} from ${envName}?`}
        description="Detach is not delete. Surviving bindings and credentials are unchanged."
        confirm="Detach alias"
        writeKey={['detach', `${r.id}:${ask.alias}`]}
        run={(key) => detachResource(host, status, envId, r.id, ask.alias, key)}
      >
        <Bullets
          items={[
            'Only this alias and its names are removed. The data stays.',
            'A resource no alias uses becomes Unused: it keeps its data and stays provisioned until you delete it in iii cloud.',
            'Deploy without the alias to keep it detached: a worker that still reads it keeps this refused.',
          ]}
        />
      </Confirm>
    )
  }
  return <AliasDialog {...common} {...{ host, status, envId, envName }} ask={ask} />
}

/** + Schema and Bind: one alias typed, the names its workers get shown before the write. */
function AliasDialog({
  ask,
  host,
  status,
  envId,
  envName,
  ...common
}: {
  ask: Extract<Ask, { type: 'schema' | 'bind' }>
  host: Host
  status: Status
  envId: string
  envName: string
  onClose: () => void
  onDone: () => void
  locked: boolean
}) {
  const [alias, setAlias] = useState('')
  const schema = ask.type === 'schema'
  const database = schema ? ask.database : undefined
  const r = schema ? ask.database.resource : ask.resource
  const [login, setLogin] = useState(r.credential_options?.[0]?.id ?? '')
  // The plan says which alias the database's others are in; read as the dialog opens.
  const plan = useCloud<PlanReview>(host, status, schema ? envId : null, '/plan')
  const placed = (plan.data?.plan.resources ?? []).flatMap((p) =>
    p.kind === 'database' && p.postgres ? [{ alias: p.alias, ...p.postgres }] : [],
  )
  const anchor = database ? (anchorOf(database, placed) ?? database.name) : ''
  const taken = schema
    ? [...(database?.schemas.map((s) => s.name) ?? []), ...(database?.connections.map((c) => c.alias) ?? [])]
    : []
  const bad = alias
    ? !ALIAS.test(alias)
      ? 'Start with a letter; then lowercase letters, digits or _ (up to 30).'
      : schema && POSTGRES_OWN(alias)
        ? `${alias} is Postgres's own name.`
        : taken.includes(alias)
          ? `${alias} is already here.`
          : undefined
    : undefined
  const names = connectionNames(schema ? 'database' : (r.kind as ResourceKind), alias || 'name')
  const choices = r.credential_options ?? []
  return (
    <Confirm
      {...common}
      title={schema ? `Add a schema to ${database?.name} in ${envName}` : `Bind ${r.alias} to an alias in ${envName}`}
      description={
        schema
          ? 'A schema of its own in this database, owned by a login of its own. Nothing else moves.'
          : 'It keeps its data under a new alias, used from the next deployment.'
      }
      confirm={schema ? 'Add schema' : 'Bind alias'}
      disabled={!alias || !!bad || (schema && plan.loading)}
      writeKey={[schema ? 'schema' : 'bind', `${r.id}:${alias}`]}
      run={(key) =>
        schema
          ? addSchema(host, status, envId, alias, anchor, key)
          : bindResource(host, status, envId, r.id, alias, !schema && choices.length > 1 ? login : undefined, key)
      }
    >
      <div className="rs-field">
        <Eyebrow>{schema ? 'Schema and connection name' : 'Alias'}</Eyebrow>
        <Input
          aria-label={schema ? 'Schema name' : 'Alias'}
          value={alias}
          placeholder={schema ? 'audit' : 'main'}
          aria-invalid={!!bad || undefined}
          onChange={(v: string) => setAlias(v.trim())}
        />
      </div>
      {bad ? (
        <p className="rs-note" role="status">
          {bad}
        </p>
      ) : null}
      {!schema && choices.length > 1 ? (
        <div className="rs-field">
          <Eyebrow>Login</Eyebrow>
          <select aria-label="Login" className="rs-select" value={login} onChange={(e) => setLogin(e.target.value)}>
            {choices.map((c) => (
              <option key={c.id} value={c.id}>
                {`${PRESET[c.preset]}${c.schema ? ` · schema ${c.schema}` : ''}`}
              </option>
            ))}
          </select>
        </div>
      ) : null}
      {schema ? <p className="rs-note">{`Added on ${anchor}'s database.`}</p> : null}
      <p className="rs-note">Its workers read:</p>
      <span className="rs-names">
        {names.map((n) => (
          <cl.CodeLine key={n}>{n}</cl.CodeLine>
        ))}
      </span>
    </Confirm>
  )
}
