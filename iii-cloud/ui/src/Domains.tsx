// An environment's domains, in Settings (the console's Domains card): its own iii.cloud address first (it can't be
// removed), then each custom domain with its state, the DNS records to set while it waits, Check now and Remove.
// Every write is the person's (`cloudData`'s addDomain / checkDomain / removeDomain, never an agent's) and a refusal
// is said in the API's own sentence.
import type { Host } from '@iii-dev/console-ui'
import { Button, Input } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import { Copy, Plus } from 'lucide-react'
import { type FormEvent, useEffect, useState } from 'react'
import { TypedConfirm } from './CheckStage'
import { ReadError } from './CloudBits'
import * as cl from './cloud'
import { addDomain, checkDomain, removeDomain, useDomains } from './cloudData'
import { dialogWriteKey, LOCKED_WHY, settleWriteKey, useLocked } from './hub'
import { plainMessage, workerError } from './model'
import { ErrorPanel, Spinner } from './parts'
import type { Domain, Status, WorkerError } from './types'

/** The API's states, as the console words them: a tone, and the word beside the dot. */
const STATE: Record<Domain['status'], [string, cl.CloudTone]> = {
  pending_dns: ['Waiting for DNS', 'warn'],
  verifying: ['Issuing certificate', 'info'],
  active: ['Active', 'ok'],
  failed: ['Certificate failed', 'alert'],
}

/** What a check found, said after it answers (the row also shows the new state). */
const checked = (now: Domain['status'], was: Domain['status']) =>
  now === 'pending_dns'
    ? "The TXT record isn't there yet. DNS can take a while to answer; check again soon."
    : now === 'verifying'
      ? 'The TXT record is there. The certificate is being issued, usually in a few minutes.'
      : now === 'failed'
        ? "The certificate couldn't be issued. Check now tries again."
        : was === 'active'
          ? 'Still active.'
          : 'Active: the certificate is issued.'

const hostOf = (url: string | null | undefined) => {
  try {
    return url ? new URL(url).host : null
  } catch {
    return null
  }
}

const asError = (err: unknown): WorkerError => workerError(err, errorCode(err), errorMessage(err))

/** A DNS name or value as a code line with its Copy. */
function Copyable({ what, value }: { what: string; value: string }) {
  const copy = useCopyFlash(value, 5000)
  return (
    <span className="cl-dom-copy">
      <cl.CodeLine>{value}</cl.CodeLine>
      <Button variant="secondary" size="sm" aria-label={`Copy the ${what}`} onClick={copy.copy}>
        <Copy aria-hidden />
        {copy.state === 'copied' ? 'Copied' : 'Copy'}
      </Button>
    </span>
  )
}

/** The records a domain asks for: the TXT that proves it, and the CNAME that brings its traffic to the address. */
function Records({ domain, address }: { domain: Domain; address: string | null }) {
  const rows = [
    { type: 'TXT', name: domain.verification.name, value: domain.verification.value },
    ...(address ? [{ type: 'CNAME', name: domain.hostname, value: address }] : []),
  ]
  return (
    <div className="cl-dom-records">
      {rows.map((r) => (
        <div key={r.type} className="cl-dom-rec">
          <cl.Stamp>{r.type}</cl.Stamp>
          <span className="cl-dom-recfield">
            <span className="iii-cloud-desc">Name</span>
            <Copyable what={`${r.type} name`} value={r.name} />
          </span>
          <span className="cl-dom-recfield">
            <span className="iii-cloud-desc">Value</span>
            <Copyable what={`${r.type} value`} value={r.value} />
          </span>
        </div>
      ))}
    </div>
  )
}

function Row({
  host,
  status,
  envId,
  domain,
  address,
  locked,
  onChanged,
  onRemove,
}: {
  host: Host
  status: Status
  envId: string
  domain: Domain
  address: string | null
  locked: boolean
  onChanged: (d: Domain) => void
  onRemove: () => void
}) {
  const [busy, setBusy] = useState(false)
  const [said, setSaid] = useState<string | null>(null)
  const [error, setError] = useState<WorkerError | null>(null)
  const [word, tone] = STATE[domain.status]
  const check = async () => {
    setBusy(true)
    setSaid(null)
    setError(null)
    try {
      const now = await checkDomain(host, status, envId, domain.id, dialogWriteKey('domain-check', domain.id))
      settleWriteKey('domain-check', domain.id)
      setSaid(checked(now.status, domain.status))
      onChanged(now)
    } catch (err) {
      settleWriteKey('domain-check', domain.id, err)
      setError(asError(err))
    } finally {
      setBusy(false)
    }
  }
  return (
    <li className="cl-dom-row" aria-label={domain.hostname}>
      <div className="cl-dom-line">
        <span className="cl-dom-name iii-cloud-mono">{domain.hostname}</span>
        <cl.StatePill tone={tone}>{word}</cl.StatePill>
        <span className="cl-dom-actions">
          {domain.status !== 'active' ? (
            <Button variant="secondary" size="sm" disabled={busy || locked} onClick={() => void check()}>
              {busy ? <Spinner /> : null}
              {busy ? 'Checking…' : 'Check now'}
            </Button>
          ) : null}
          <Button
            variant="secondary"
            size="sm"
            aria-label={`Remove ${domain.hostname}`}
            disabled={busy || locked}
            onClick={onRemove}
          >
            Remove
          </Button>
        </span>
      </div>
      {domain.status !== 'active' ? <Records domain={domain} address={address} /> : null}
      {said ? (
        <p className="iii-cloud-desc" role="status">
          {said}
        </p>
      ) : null}
      {error ? <ErrorPanel error={error} /> : null}
    </li>
  )
}

function AddForm({
  host,
  status,
  envId,
  locked,
  onAdded,
  onCancel,
}: {
  host: Host
  status: Status
  envId: string
  locked: boolean
  onAdded: (d: Domain) => void
  onCancel: () => void
}) {
  const [name, setName] = useState('')
  const [empty, setEmpty] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<WorkerError | null>(null)
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    const hostname = name.trim().toLowerCase()
    setEmpty(!hostname)
    if (!hostname) return
    setBusy(true)
    setError(null)
    try {
      const made = await addDomain(host, status, envId, hostname, dialogWriteKey('domain-add', hostname))
      settleWriteKey('domain-add', hostname)
      onAdded(made)
    } catch (err) {
      settleWriteKey('domain-add', hostname, err)
      setError(asError(err))
    } finally {
      setBusy(false)
    }
  }
  return (
    <form className="cl-dom-add" onSubmit={submit} noValidate aria-label="Add a domain">
      <label htmlFor="cl-dom-host">Hostname</label>
      <div className="cl-dom-addrow">
        <Input
          id="cl-dom-host"
          aria-label="Hostname"
          value={name}
          onChange={(v: string) => {
            setName(v)
            setEmpty(false)
          }}
          placeholder="app.example.com"
          autoComplete="off"
          spellCheck={false}
          autoFocus
        />
        <Button variant="primary" type="submit" disabled={busy || locked}>
          {busy ? <Spinner /> : null}
          {busy ? 'Adding…' : 'Add'}
        </Button>
        <Button variant="secondary" disabled={busy} onClick={onCancel}>
          Cancel
        </Button>
      </div>
      <p className="iii-cloud-desc" role={empty ? 'alert' : undefined}>
        {empty
          ? 'Enter a hostname.'
          : 'A domain or subdomain you own, such as app.example.com. Next, you set its DNS records.'}
      </p>
      {error ? <ErrorPanel error={error} /> : null}
    </form>
  )
}

/** The environment's addresses, in Settings. */
export function Domains({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const locked = useLocked(host, status)
  const env = status.project?.environments.find((e) => e.id === envId)?.name ?? 'this environment'
  const own = hostOf(status.project?.environment?.id === envId ? status.project.environment.url : null)
  const list = useDomains(host, status, envId)
  // What a write answered, until the read has it too: a new domain shows its records at once.
  const [latest, setLatest] = useState<Record<string, Domain>>({})
  const [adding, setAdding] = useState(false)
  const [removing, setRemoving] = useState<Domain | null>(null)
  const [removeError, setRemoveError] = useState<WorkerError | null>(null)
  const [gone, setGone] = useState<string | null>(null)
  const read = list.data?.domains ?? []
  // A read that arrives after a write is the newer word: the write's answer stays only for what the read lacks.
  useEffect(() => {
    const seen = list.data?.domains ?? []
    setLatest((l) =>
      seen.some((d) => d.id in l)
        ? Object.fromEntries(Object.entries(l).filter(([id]) => !seen.some((d) => d.id === id)))
        : l,
    )
  }, [list.data])
  const domains = [
    ...read.map((d) => latest[d.id] ?? d),
    ...Object.values(latest).filter((d) => !read.some((r) => r.id === d.id)),
  ].filter((d) => d.id !== gone)
  const changed = (d: Domain) => {
    setLatest((l) => ({ ...l, [d.id]: d }))
    list.refetch()
  }
  const confirmRemove = async () => {
    if (!removing) return false
    setRemoveError(null)
    try {
      await removeDomain(host, status, envId, removing.id, dialogWriteKey('domain-remove', removing.id))
      settleWriteKey('domain-remove', removing.id)
    } catch (err) {
      settleWriteKey('domain-remove', removing.id, err)
      // A 404 is a domain already gone: what was asked for.
      if (asError(err).status !== 404) {
        setRemoveError(asError(err))
        return false
      }
    }
    setLatest((l) => Object.fromEntries(Object.entries(l).filter(([id]) => id !== removing.id)))
    setGone(removing.id)
    list.refetch()
    return true
  }
  return (
    <>
      <cl.Panel
        title="Domains"
        count={domains.length + 1}
        aria-label="Domains"
        role="region"
        flush
        end={
          <Button variant="secondary" size="sm" disabled={locked || adding} onClick={() => setAdding(true)}>
            <Plus aria-hidden />
            Add a domain
          </Button>
        }
      >
        {locked ? (
          <p className="iii-cloud-desc cl-dom-pad" role="status">
            {LOCKED_WHY}
          </p>
        ) : null}
        {adding ? (
          <AddForm
            host={host}
            status={status}
            envId={envId}
            locked={locked}
            onAdded={(d) => {
              setAdding(false)
              setGone(null)
              changed(d)
            }}
            onCancel={() => setAdding(false)}
          />
        ) : null}
        <ul className="cl-dom-list">
          <li className="cl-dom-row" aria-label="iii.cloud address">
            <div className="cl-dom-line">
              <span className="cl-dom-name iii-cloud-mono">{own ?? `${env}'s own address`}</span>
              <cl.StatePill tone={own ? 'ok' : 'idle'}>{own ? 'Active' : 'Not live yet'}</cl.StatePill>
              <span className="iii-cloud-desc cl-dom-actions">Its own iii.cloud address. It can't be removed.</span>
            </div>
          </li>
          {domains.map((d) => (
            <Row
              key={d.id}
              host={host}
              status={status}
              envId={envId}
              domain={d}
              address={own}
              locked={locked}
              onChanged={changed}
              onRemove={() => {
                setRemoveError(null)
                setRemoving(d)
              }}
            />
          ))}
        </ul>
        {list.error ? (
          <div className="cl-dom-pad">
            <ReadError
              headline="iii cloud didn't answer"
              detail={`${plainMessage(list.error)} The domains of ${env} are not shown until it does.`}
              retry={list.refetch}
            />
          </div>
        ) : null}
        {!list.error && !list.loading && domains.length === 0 ? (
          <p className="iii-cloud-desc cl-dom-pad">
            {`A custom domain is a name you own, such as app.example.com, that serves ${env} too. It gets its own certificate, and ${own ?? 'its iii.cloud address'} keeps working.`}
          </p>
        ) : null}
      </cl.Panel>
      <TypedConfirm
        open={removing !== null}
        onOpenChange={(o) => {
          if (!o) setRemoving(null)
        }}
        name={removing?.hostname ?? ''}
        typed={false}
        title={`Remove ${removing?.hostname ?? ''}?`}
        description={`${removing?.hostname ?? ''} stops answering now. Its route and certificate are removed, and the name can be added again later. Remove its DNS records at your provider too.`}
        confirmLabel="Remove domain"
        busyLabel="Removing…"
        onConfirm={confirmRemove}
        error={removeError ? <ErrorPanel error={removeError} /> : null}
        locked={locked ? LOCKED_WHY : null}
      />
    </>
  )
}
