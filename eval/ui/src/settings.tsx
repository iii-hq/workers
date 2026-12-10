import {
  Button,
  Input,
  SettingsField,
  SettingsList,
  SettingsRow,
  SettingsSection,
  Skeleton,
  StatusDot,
  Switch,
} from '@iii-dev/console-ui'
import { formatRelative } from '@iii-dev/console-ui/format'
import { useEffect, useState } from 'react'
import type { EvalApi } from './api'
import { ago, type ConfigForm, configPatch, FIELDS, fmtDateTime, fmtInt, toForm } from './model'
import { ErrorPanel, useAct, useLoad } from './shared'
import type { ConfigResponse, Health } from './types'

const SECTION_HINT: Record<string, string> = {
  Repositories: 'Where campaigns are read from and where fixes and pull requests go.',
  Reading: 'How campaigns are fetched from GitHub with the logged-in gh.',
  Proof: 'The E2E that runs twice to prove a fix.',
  'Claude Code': 'How the official Claude Code CLI is run on this machine.',
  'Pull request': 'What happens after a proof says improved.',
}

export function SettingsTab({ api, setDirty }: { api: EvalApi; setDirty?: (dirty: boolean) => void }) {
  const cfg = useLoad(api.config, [], (d) => (d?.ingest.running ? 3000 : false))
  const [form, setForm] = useState<ConfigForm | null>(null)
  const save = useAct()
  const [saved, setSaved] = useState(false)

  // The form starts from the saved config; later refreshes (the ingest poll) never overwrite what was typed.
  useEffect(() => {
    if (cfg.data && !form) setForm(toForm(cfg.data.config))
  }, [cfg.data, form])

  const computed = cfg.data && form ? configPatch(cfg.data.config, form) : null
  const dirty = computed ? Object.keys(computed.patch).length > 0 : false
  useEffect(() => {
    setDirty?.(dirty)
    return () => setDirty?.(false)
  }, [dirty])

  if (cfg.loading || (cfg.data && !form)) {
    return <div className="eval-ui-scroll"><div className="eval-ui-skeletons" aria-busy="true">{[0, 1, 2, 3].map((i) => <Skeleton key={i} className="eval-ui-skel-row" />)}</div></div>
  }
  if (!cfg.data || !form) {
    return <div className="eval-ui-scroll"><ErrorPanel headline="Could not load the configuration" message={cfg.error ?? 'Unknown error'} onRetry={cfg.reload} /></div>
  }

  const { config, health, ingest, data_dir } = cfg.data
  const { patch, errors } = computed!
  const changed = dirty
  const invalid = Object.keys(errors).length > 0

  const set = (id: string, value: string | boolean) => {
    setSaved(false)
    setForm({ ...form, [id]: value })
  }
  const submit = async () => {
    const res = await save.act('save', () => api.configure(patch))
    if (res) {
      setSaved(true)
      setForm(toForm(res.config))
      cfg.reload()
    }
  }

  return (
    <div className="eval-ui-scroll">
      <div className="eval-ui-settings">
        <SettingsSection title="Health" description="What the eval needs on this machine to read campaigns and run fixes.">
          <SettingsList>
            <HealthRow label="GitHub CLI (gh)" h={health.gh} fix="Run gh auth login on the host." />
            <HealthRow label="Claude Code" h={health.claude} fix="Install the claude CLI and log in on the host." />
            <HealthRow label="Local checkout" h={health.repo} fix="Set the checkout path below to a clone of the workers repository." />
          </SettingsList>
        </SettingsSection>

        <SettingsSection title="Data" description="Everything the eval stores is plain JSON in this folder.">
          <SettingsList>
            <SettingsRow label="Data folder" control={<code className="eval-ui-wrap">{data_dir}</code>} />
            <IngestRows ingest={ingest} />
          </SettingsList>
        </SettingsSection>

        {Object.keys(SECTION_HINT).map((section) => (
          <SettingsSection key={section} title={section} description={SECTION_HINT[section]}>
            <SettingsList>
              {FIELDS.filter((f) => f.section === section).map((f) => (
                <SettingsField
                  key={f.id}
                  id={`eval-${f.id}`}
                  field={f.id}
                  label={f.label}
                  description={f.description}
                  error={errors[f.id]}
                  layout={f.kind === 'bool' ? 'inline' : 'auto'}
                  controlSize={f.kind === 'bool' ? 'fit' : f.kind === 'int' ? 'compact' : 'default'}
                  renderControl={(p) =>
                    f.kind === 'bool' ? (
                      <Switch {...p} checked={form[f.id] === true} onChange={(e) => set(f.id, e.target.checked)} />
                    ) : (
                      <Input {...p} value={String(form[f.id])} preserveCase onChange={(v) => set(f.id, v)} inputMode={f.kind === 'int' ? 'numeric' : undefined} />
                    )
                  }
                />
              ))}
            </SettingsList>
          </SettingsSection>
        ))}

        <div className="eval-ui-savebar">
          <span className="eval-ui-hint" role="status">
            {save.error ? '' : saved && !changed ? 'Saved.' : changed ? 'Unsaved changes.' : 'No changes.'}
          </span>
          <Button variant="ghost" onClick={() => setForm(toForm(config))} disabled={!changed || save.busy !== null}>Discard</Button>
          <Button variant="primary" onClick={submit} disabled={!changed || invalid || save.busy !== null}>
            {save.busy ? 'Saving…' : 'Save'}
          </Button>
        </div>
        {save.error ? <ErrorPanel headline="Could not save" message={save.error} /> : null}
        {invalid && changed ? <p className="eval-ui-hint">Fix the highlighted fields to save.</p> : null}
      </div>
    </div>
  )
}

function HealthRow({ label, h, fix }: { label: string; h: Health; fix: string }) {
  return (
    <SettingsRow
      label={label}
      description={h.ok ? undefined : fix}
     
      control={
        <span className="eval-ui-health">
          <StatusDot tone={h.ok ? 'ok' : 'alert'} aria-hidden />
          <span className="eval-ui-wrap">{h.ok ? 'Ready' : 'Not ready'}: {h.detail || 'no details'}</span>
        </span>
      }
    />
  )
}

function IngestRows({ ingest }: { ingest: ConfigResponse['ingest'] }) {
  return (
    <>
      <SettingsRow
        label="Reading campaigns"
       
        control={
          <span className="eval-ui-health">
            <StatusDot tone={ingest.running ? 'accent' : 'ghost'} pulse={ingest.running} aria-hidden />
            {ingest.running ? 'Reading now' : 'Idle'}
          </span>
        }
      />
      <SettingsRow
        label="Last read"
       
        control={ingest.last_finished_at ? `${fmtDateTime(ingest.last_finished_at)} (${ago(formatRelative(ingest.last_finished_at))})` : 'Never'}
      />
      <SettingsRow label="Stored" control={`${fmtInt(ingest.runs)} campaigns, ${fmtInt(ingest.cases)} cases`} />
      {ingest.last_error ? <SettingsRow label="Last error" control={<span className="eval-ui-wrap">{ingest.last_error}</span>} /> : null}
    </>
  )
}
