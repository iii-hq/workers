import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Input,
  type SecretKeyFieldProps,
  Select,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import type { SourceKind } from '@iii-workers/device-ui'
import { type ComponentType, type ReactNode, useId, useState } from 'react'
import type { Account, Checked, SettingsApi } from './api'
import { type Entry, finished, missing, textOf } from './settings'

/* The windows are T3 Code's DeviceHostEditor, EasDeviceHostEditor and
   SimlockDeviceHostEditor (MIT, Copyright (c) 2026 T3 Tools Inc.), for one
   server and with the console's own parts. */

const WORDS: Record<SourceKind, { what: string; about: string; token?: string }> = {
  ssh: {
    what: 'machine over SSH',
    about:
      'This server connects with its own SSH settings and keys, without a password. A small helper for simulators is installed there when its devices are first listed; it needs Node.js 22.12.',
  },
  expo: {
    what: 'Expo Simulators',
    about:
      'Simulators in Expo’s cloud, charged to the Expo account of this token until they are closed. Nothing starts without a person’s yes.',
    token: 'Expo access token',
  },
  simlock: {
    what: 'Simlock pool',
    about:
      'A computer with Simlock lends its simulators and emulators. Its token gives a shell there: make one with the role “agent”, for this server alone.',
    token: 'Agent token',
  },
}

function Field({ label, children, hint }: { label: string; children: (id: string) => ReactNode; hint?: string }) {
  const id = useId()
  return (
    <div className="devices-ui-field">
      <label htmlFor={id}>{label}</label>
      {children(id)}
      {hint ? <p className="devices-ui-hint">{hint}</p> : null}
    </div>
  )
}

export function SourceEditor({
  api,
  kind,
  entry,
  settings,
  removed,
  SecretField,
  onSave,
  onClose,
}: {
  api: SettingsApi
  kind: SourceKind
  /** As it is in the settings, or a new one without an id. */
  entry: Entry
  settings: Entry
  /** Somebody took it out while this was open. */
  removed: boolean
  SecretField?: ComponentType<SecretKeyFieldProps>
  onSave: (next: Entry) => void
  onClose: () => void
}) {
  const [draft, setDraft] = useState(entry)
  const [checked, setChecked] = useState<Checked | 'asking' | null>(null)
  const [account, setAccount] = useState<Account | 'asking' | { why: string } | null>(null)
  const isNew = !entry.id
  const next = finished(kind, draft, settings)
  const problem = missing(kind, draft)
  const words = WORDS[kind]
  const set = (key: string, value: string | number | undefined) => {
    setChecked(null)
    setDraft((now) => {
      const { [key]: _, ...rest } = now
      return value === undefined ? rest : { ...rest, [key]: value }
    })
  }

  const text = (key: string, label: string, placeholder?: string, hint?: string, mono = true) => (
    <Field label={label} hint={hint}>
      {(id) => (
        <Input
          id={id}
          value={textOf(draft[key])}
          placeholder={placeholder}
          onChange={(value) => set(key, value)}
          className={mono ? 'devices-ui-mono' : undefined}
        />
      )}
    </Field>
  )
  const number = (key: string, label: string, usual: number, [min, max]: [number, number]) => (
    <Field label={label}>
      {(id) => (
        <Input
          id={id}
          type="number"
          inputMode="numeric"
          min={min}
          max={max}
          value={typeof draft[key] === 'number' ? String(draft[key]) : ''}
          placeholder={String(usual)}
          onChange={(value) => {
            const n = Number.parseInt(value, 10)
            set(key, Number.isNaN(n) ? undefined : Math.min(max, Math.max(min, n)))
          }}
        />
      )}
    </Field>
  )

  const check = async () => {
    setChecked('asking')
    setChecked(await api.check(kind, next).catch((error): Checked => ({ ok: false, why: errorMessage(error) })))
  }
  const askAccount = async () => {
    setAccount('asking')
    setAccount(await api.account(next).catch((error) => ({ why: errorMessage(error) })))
  }
  const projects =
    account && account !== 'asking' && 'accounts' in account ? account.accounts.flatMap((one) => one.projects) : []

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="devices-ui-editor">
        <DialogTitle>{isNew ? `Add ${words.what}` : `Edit ${textOf(entry.name) || words.what}`}</DialogTitle>
        <DialogDescription>{words.about}</DialogDescription>
        <form
          className="devices-ui-form"
          onSubmit={(e) => {
            e.preventDefault()
            if (!problem && !removed) onSave(next)
          }}
        >
          {text('name', 'Name', kind === 'expo' ? 'Expo Simulators' : 'Mac mini', undefined, false)}
          {kind === 'ssh' ? (
            <>
              {text('target', 'SSH target', 'user@host or SSH alias')}
              <details className="devices-ui-options" open={Boolean(entry.identity_file || entry.port) || undefined}>
                <summary>SSH options</summary>
                <div className="devices-ui-pair">
                  {text('identity_file', 'Identity file', 'As in the SSH settings')}
                  {number('port', 'Port', 22, [1, 65_535])}
                </div>
              </details>
            </>
          ) : null}
          {kind === 'simlock'
            ? text('url', 'Address', 'https://simlock.example.com', 'HTTPS, or this same machine.')
            : null}
          {words.token ? (
            SecretField ? (
              <SecretField
                name={textOf(next.token).replace(/^secret:\/\//i, '')}
                label={words.token}
                value={textOf(draft.token) || undefined}
                consumers={['devices']}
                onChange={(token) => set('token', token)}
              />
            ) : (
              text('token', words.token, textOf(next.token), 'Its name in the secrets worker, never the token itself.')
            )
          ) : null}
          {kind === 'expo' ? (
            <>
              <div className="devices-ui-check">
                <Button
                  type="button"
                  variant="secondary"
                  size="sm"
                  onClick={() => void askAccount()}
                  disabled={account === 'asking'}
                >
                  {account === 'asking' ? 'Asking Expo…' : 'Check account'}
                </Button>
                {account && account !== 'asking' ? (
                  <p role="status" className="devices-ui-hint">
                    {'why' in account ? account.why : `Signed in as ${account.signed_in_as}.`}
                  </p>
                ) : null}
              </div>
              {projects.length > 0 ? (
                <Field label="Expo project" hint="Sessions are charged to this project’s account.">
                  {(id) => (
                    <Select
                      id={id}
                      value={textOf(draft.project)}
                      placeholder="Choose a project"
                      options={projects.map((project) => ({ value: project.id, label: project.name }))}
                      onChange={(value) => set('project', value)}
                    />
                  )}
                </Field>
              ) : (
                text(
                  'project',
                  'Expo project',
                  'The projectId of its app config',
                  'Sessions are charged to this project’s account. Check the account to choose from a list.',
                )
              )}
            </>
          ) : null}
          <div className="devices-ui-limits">
            {number('max_devices', 'Devices at once', kind === 'simlock' ? 1 : 2, [1, 20])}
            {kind === 'simlock' ? number('max_minutes', 'Minutes each', 120, [5, 240]) : null}
            {kind === 'expo' ? number('max_minutes', 'Session minutes', 30, [1, 115]) : null}
            {kind === 'expo' ? number('idle_minutes', 'Idle minutes', 10, [1, 60]) : null}
            {kind === 'expo' ? number('cents_per_minute', 'US cents a minute', 10, [1, 1000]) : null}
            {kind === 'expo' ? number('max_cents_per_day', 'US cents a day', 600, [1, 100_000]) : null}
          </div>
          {kind === 'expo' ? (
            <p className="devices-ui-hint">
              The smaller limit holds: this one, or that of all Expo sources together, 60 minutes in 24 hours. Only a
              command on the worker’s computer changes the second: <code>devices allow</code>, see its README.
            </p>
          ) : null}
          {kind === 'ssh' ? (
            <div className="devices-ui-check">
              <Button
                type="button"
                variant="secondary"
                size="sm"
                onClick={() => void check()}
                disabled={Boolean(problem) || checked === 'asking'}
              >
                {checked === 'asking' ? 'Connecting…' : 'Test connection'}
              </Button>
              {checked && checked !== 'asking' ? <CheckResult checked={checked} /> : null}
            </div>
          ) : null}
          {removed ? <StatusPanel role="alert" variant="alert" headline="This source no longer exists." /> : null}
          <div className="devices-ui-actions">
            {problem && textOf(draft.name) ? <p className="devices-ui-hint">{problem}</p> : null}
            <Button type="button" variant="ghost" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={Boolean(problem) || removed}>
              {isNew ? 'Add source' : 'Apply'}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function CheckResult({ checked }: { checked: Checked }) {
  if (!checked.ok) return <StatusPanel role="status" variant="alert" headline="It can’t connect" detail={checked.why} />
  return (
    <ul className="devices-ui-found" role="status">
      {(checked.platforms ?? []).map(({ platform, missing: lacks }) => (
        <li key={platform} data-there={lacks ? undefined : true}>
          {platform === 'ios' ? 'iOS' : 'Android'}: {lacks ?? 'available'}
        </li>
      ))}
    </ul>
  )
}
