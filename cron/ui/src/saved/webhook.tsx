import {
  Button,
  type Host,
  Input,
  Selector,
  ShadcnDialog,
  ShadcnDialogContent,
  ShadcnDialogDescription,
  ShadcnDialogFooter,
  ShadcnDialogTitle,
  StatusPanel,
  Switch,
} from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useId, useState } from 'react'
import { Field } from '../components'
import type { Filter, Schedule, Webhook } from '../lib/schedules'

const name = (id: string, generation: string) => `CRON_WEBHOOK_${id}_${generation}`
const token = () =>
  Array.from(crypto.getRandomValues(new Uint8Array(32)), (b) => b.toString(16).padStart(2, '0')).join('')

export function WebhookStatus({ host, schedule }: { host: Host; schedule: Schedule }) {
  const [status, setStatus] = useState('Checking webhook key…')
  useEffect(() => {
    const generation = schedule.webhook?.generation
    if (!generation) {
      setStatus('Webhook needs a signing key')
      return
    }
    let current = true
    type Meta = { consumers: string[]; created_by?: string }
    void host.iii
      .call<Meta | null>('secrets::get', { name: name(schedule.id, generation) })
      .then((meta) => {
        if (current)
          setStatus(
            meta && !meta.created_by && meta.consumers.join() === 'cron'
              ? 'Webhook key listed'
              : 'Webhook needs a signing key',
          )
      })
      .catch(() => {
        if (current) setStatus('Cannot check webhook key')
      })
    return () => {
      current = false
    }
  }, [host, schedule])
  return <> · {status}</>
}

function originOf(text: string) {
  try {
    const url = new URL(text)
    if (url.protocol === 'https:' && !url.username && !url.password && url.pathname === '/' && !url.search && !url.hash)
      return url.origin
  } catch {
    return undefined
  }
}

function example(address: string, settings: Webhook['signature']) {
  const header = settings === 'plain' ? 'X-Signature-256' : 'X-Hub-Signature-256'
  const prefix = settings === 'plain' ? '' : 'sha256='
  if (!/^https:\/\/[a-zA-Z0-9.:[\]-]+\/webhooks\/cron\/[a-f0-9]{64}$/.test(address)) return ''
  const sign = `sig=$(python3 -c 'import getpass, hashlib, hmac, sys; print(hmac.new(getpass.getpass("Signing key: ").encode(), sys.argv[1].encode(), hashlib.sha256).hexdigest())' "$body") && `
  const signature = ` -H "${header}: ${prefix}$sig"`
  return `body='{"action":"opened","pull_request":{"title":"Webhook test"}}'; ${sign}curl -i -H 'Content-Type: application/json' -H 'X-GitHub-Event: pull_request'${signature} --data-binary "$body" '${address}'`
}

function Copy({ label, value }: { label: string; value: string }) {
  const [message, setMessage] = useState('')
  return (
    <Field label={label}>
      <div className="cron-webhook-copy">
        <code>{value}</code>
        <Button
          type="button"
          size="sm"
          variant="secondary"
          aria-label={`Copy ${label}`}
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(value)
              setMessage('Copied')
            } catch {
              setMessage('Select and copy manually')
            }
          }}
        >
          Copy
        </Button>
      </div>
      <span role="status">{message}</span>
    </Field>
  )
}

function Filters({ rows, onChange }: { rows: Filter[]; onChange: (rows: Filter[]) => void }) {
  const change = (index: number, fields: Partial<Filter>) =>
    onChange(rows.map((row, i) => (i === index ? { ...row, ...fields } : row)))
  return (
    <Field label="Only when all filters match" hint="Use a dot path such as body.action. Missing fields never match.">
      {rows.map((row, index) => (
        <div key={index} className="cron-webhook-filter">
          <Input aria-label={`Field ${index + 1}`} value={row.path} onChange={(path) => change(index, { path })} />
          <Selector
            aria-label={`Comparison ${index + 1}`}
            value={row.op}
            options={[
              { value: 'equals', label: 'Equals' },
              { value: 'not_equals', label: 'Not equal to' },
              { value: 'one_of', label: 'One of' },
            ]}
            onChange={(op) => change(index, { op: op as Filter['op'], values: [row.values[0]] })}
          />
          <Input
            aria-label={`Value ${index + 1}`}
            placeholder={row.op === 'one_of' ? 'Comma separated' : 'Value'}
            value={row.values.join(',')}
            onChange={(text) => change(index, { values: row.op === 'one_of' ? text.split(',') : [text] })}
          />
          <Button
            type="button"
            size="sm"
            variant="secondary"
            aria-label={`Remove filter ${index + 1}`}
            onClick={() => onChange(rows.filter((_, i) => i !== index))}
          >
            Remove
          </Button>
        </div>
      ))}
      <Button
        type="button"
        variant="secondary"
        size="sm"
        disabled={rows.length >= 16}
        onClick={() => onChange([...rows, { path: 'body.action', op: 'equals', values: ['opened'] }])}
      >
        Add filter
      </Button>
    </Field>
  )
}

export function WebhookDialog({ host, schedule, onClose }: { host: Host; schedule: Schedule; onClose: () => void }) {
  const id = useId()
  const [original] = useState(schedule)
  const previous = original.webhook
  const [enabled, setEnabled] = useState(!!previous)
  const [signature, setSignature] = useState<Webhook['signature']>(previous?.signature ?? 'github')
  const [filters, setFilters] = useState<Filter[]>(previous?.filters ?? [])
  const [rotate, setRotate] = useState(!previous?.generation)
  const [key, setKey] = useState('')
  const [shown, setShown] = useState('')
  const [origin, setOrigin] = useState('')
  const [busy, setBusy] = useState(false)
  const [saved, setSaved] = useState(false)
  const [error, setError] = useState('')
  const [hook, setHook] = useState(previous)
  const path = hook && `/webhooks/cron/${hook.endpoint}`
  const address = path && originOf(origin) ? `${originOf(origin)}${path}` : undefined
  const save = async () => {
    if (busy || !original.revision) return
    if (enabled && rotate && key && new TextEncoder().encode(key.trim()).length < 16) {
      setError('Enter at least 16 bytes or leave the signing key blank.')
      return
    }
    setBusy(true)
    setError('')
    try {
      const generation = enabled && rotate ? token() : previous?.generation
      const secret = enabled && rotate ? key || token() : ''
      if (secret && generation) {
        const vaultName = name(original.id, generation)
        // Keep the key out of the vault's masked hint too.
        const written = await host.iii.call<{ name: string }>('secrets::set', {
          name: vaultName,
          value: `cron:v1:${secret}:end`,
          consumers: ['cron'],
        })
        if (written?.name !== vaultName) throw new Error()
      }
      const answer = await host.iii.call<{ schedule: { id: string; webhook?: Webhook } }>('cron::schedules::update', {
        id: original.id,
        revision: original.revision,
        webhook: enabled ? { signature, filters, generation } : null,
      })
      const next = answer.schedule.webhook
      if (
        answer.schedule.id !== original.id ||
        !!next !== enabled ||
        (next && (!/^[a-f0-9]{64}$/.test(next.endpoint) || next.generation !== generation))
      )
        throw new Error()
      setHook(next)
      setShown(secret)
      setSaved(true)
    } catch (failure) {
      const code = errorCode(failure)
      if (code === 'REVISION_CONFLICT') setError('The schedule changed. Reopen Webhook to review it.')
      else if (code === 'INVALID_WEBHOOK') setError(errorMessage(failure))
      else setError('Could not confirm the change. Reopen Webhook to check the settings before trying again.')
    } finally {
      setKey('')
      setBusy(false)
    }
  }

  return (
    <ShadcnDialog
      open
      onOpenChange={(open: boolean, details?: { reason?: string }) => {
        if (!open && !busy && details?.reason !== 'outside-press') onClose()
      }}
    >
      <ShadcnDialogContent className="cron-edit">
        <ShadcnDialogTitle>Webhook for {schedule.name}</ShadcnDialogTitle>
        <ShadcnDialogDescription>
          A POST can start this schedule between timed runs. Pausing stops both.
        </ShadcnDialogDescription>
        {error ? <StatusPanel role="alert" variant="alert" headline="Webhook unavailable" detail={error} /> : null}
        <div className="cron-edit-form">
          {!schedule.enabled ? <p className="cron-saved-none">Resume the schedule to accept deliveries.</p> : null}
          {saved ? <p role="status">{hook ? 'Webhook saved.' : 'Webhook switched off.'}</p> : null}
          {shown ? <Copy label="Signing key · shown once" value={shown} /> : null}
          {path && hook ? (
            <>
              <Field
                label="Public webhook origin"
                htmlFor={`${id}-origin`}
                hint="Use your HTTPS webhook listener, never the Console address."
              >
                <Input
                  id={`${id}-origin`}
                  value={origin}
                  placeholder="https://hooks.example.org"
                  onChange={setOrigin}
                />
              </Field>
              {origin && !address ? <span role="alert">Enter an HTTPS origin without a path.</span> : null}
              <Copy label={address ? 'Address' : 'Webhook path'} value={address ?? path} />
              {address ? <Copy label="Try with curl" value={example(address, hook.signature)} /> : null}
              <p className="cron-saved-none">
                Enter the origin to get a curl example. It sends a real request. Adjust it to match your filters.
                Identical bodies are ignored for one hour.
              </p>
            </>
          ) : null}
          {!saved ? (
            <>
              <Field label="Enable webhook" htmlFor={`${id}-enabled`}>
                <Switch
                  id={`${id}-enabled`}
                  checked={enabled}
                  disabled={busy}
                  onChange={(event) => setEnabled(event.target.checked)}
                />
              </Field>
              {enabled ? (
                <>
                  <Field label="Signature" htmlFor={`${id}-preset`}>
                    <Selector
                      id={`${id}-preset`}
                      aria-label="Signature"
                      value={signature}
                      options={[
                        { value: 'github', label: 'GitHub · HMAC-SHA256' },
                        { value: 'plain', label: 'Plain · HMAC-SHA256' },
                      ]}
                      onChange={(value) => setSignature(value === 'plain' ? 'plain' : 'github')}
                    />
                  </Field>
                  {rotate ? (
                    <Field
                      label="Signing key"
                      htmlFor={`${id}-key`}
                      hint="Leave blank to generate one or enter at least 16 bytes."
                    >
                      <Input
                        id={`${id}-key`}
                        type="password"
                        autoComplete="new-password"
                        value={key}
                        onChange={setKey}
                      />
                    </Field>
                  ) : (
                    <Button variant="secondary" onClick={() => setRotate(true)}>
                      New key
                    </Button>
                  )}
                  {rotate && previous ? <p role="alert">Saving replaces the old signing key.</p> : null}
                  <p className="cron-saved-none">
                    {
                      'Use {{body.pull_request.title}} or {{event}} in the saved prompt. Outside values are untrusted data.'
                    }
                  </p>
                  <Filters rows={filters} onChange={setFilters} />
                </>
              ) : null}
            </>
          ) : null}
        </div>
        <ShadcnDialogFooter>
          <Button variant="secondary" disabled={busy} onClick={onClose}>
            {saved ? 'Done' : 'Cancel'}
          </Button>
          {!saved ? (
            <Button variant="primary" disabled={busy || (!enabled && !previous)} onClick={() => void save()}>
              {busy ? 'Saving…' : enabled ? 'Save webhook' : 'Switch off webhook'}
            </Button>
          ) : null}
        </ShadcnDialogFooter>
      </ShadcnDialogContent>
    </ShadcnDialog>
  )
}
