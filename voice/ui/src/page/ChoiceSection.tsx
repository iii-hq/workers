/**
 * One side of Voice, who listens or who reads aloud: every option the engine
 * offers, and under the picked one what it still needs, in order, where the
 * sound or the text goes, and the button that makes the choice. Nothing is
 * downloaded, installed or sent anywhere without a button that says so.
 */

import { type Host, Input, type SecretKeyFieldProps, ShadcnButton, StatusPanel, Switch } from '@iii-dev/console-ui'
import { Check, Download, Volume2 } from '@iii-workers/icons'
import { type ComponentType, type ReactNode, useEffect, useId, useRef, useState } from 'react'
import {
  addWorker,
  type CheckReport,
  type Choice,
  choicesCancel,
  choicesCheck,
  choicesSet,
  type Draft,
  downloadSize,
  draftOf,
  isChanged,
  keepKey,
  keyOf,
  type LiveSource,
  liveSourcesOf,
  megabytes,
  type Need,
  noteAdded,
  optionOf,
  problemMessage,
  secretExists,
  setRequest,
  type Side,
  type SideChoices,
  takes,
  typed,
  voicesSample,
} from '../lib/choices'
import { patchConfig, setPath } from '../lib/config'
import { useBrowserPlayback } from '../lib/playback'
import { VoicePicker } from '../lib/VoicePicker'
import { OptionSelect } from '../ui/option-select'
import { StatusBadge } from '../ui/status'
import { Fact, Facts, LoadingRows, PanelBody, SectionCard, useVoiceFresh } from './shared'

const TITLES: Record<Side, { title: string; description: string; name: string; key: string }> = {
  listening: {
    title: 'Who listens',
    description: 'Turns what you say into text, for dictation and voice conversations.',
    name: 'Listening',
    key: 'VOICE_LISTENING_KEY',
  },
  reading: {
    title: 'Who reads aloud',
    description: 'Gives replies and selected text a voice.',
    name: 'Reading aloud',
    key: 'VOICE_READING_KEY',
  },
}
const TRAITS = { better: 'Sounds better', faster: 'Answers faster' } as const

export function ChoiceSection({ host, side, data, onChanged, onConfigureRouter }: {
  host: Host
  side: Side
  data: SideChoices | null
  onChanged: () => void
  onConfigureRouter: () => void
}) {
  const text = TITLES[side]
  const group = useId()
  const fresh = useVoiceFresh()
  const [picked, setPicked] = useState<string | null>(null)
  if (!data) return <SectionCard title={text.title} description={text.description}><LoadingRows rows={3} /></SectionCard>
  const option = optionOf(data, picked) ?? optionOf(data, data.getting?.option) ?? optionOf(data, data.chosen)

  return (
    <SectionCard title={text.title} description={text.description}>
      <PanelBody>
        <fieldset className="voice-setup-models" disabled={!fresh}>
          <legend className="voice-sr-only">{text.title}</legend>
          {data.options.map((entry) => (
            <label className="voice-setup-model" key={entry.id}>
              <input type="radio" name={group} value={entry.id} checked={option?.id === entry.id}
                onChange={() => setPicked(entry.id)} />
              <span className="voice-row-text">
                <span className="voice-choice">
                  <span className="voice-row-label">{entry.name}</span>
                  <OptionState data={data} option={entry} />
                </span>
                <span className="voice-row-hint">{entry.about}{facts(entry)}</span>
              </span>
            </label>
          ))}
        </fieldset>
        {data.chosen === null && !option ? (
          <p className="voice-row-hint">Nobody yet. Pick one; nothing is downloaded or sent before you say so.</p>
        ) : null}
      </PanelBody>
      {option ? (
        <OptionDetails key={option.id} host={host} side={side} data={data} option={option}
          onPick={setPicked} onChanged={onChanged} onConfigureRouter={onConfigureRouter} />
      ) : null}
    </SectionCard>
  )
}

function OptionState({ data, option }: { data: SideChoices; option: Choice }) {
  if (data.getting?.option === option.id) return <StatusBadge tone="busy">On its way</StatusBadge>
  if (data.chosen !== option.id) {
    const needs = takes(option)
    return needs ? <StatusBadge tone="off">{needs}</StatusBadge> : null
  }
  return option.ready ? <StatusBadge tone="ok">In use</StatusBadge> : <StatusBadge tone="warn">Not ready</StatusBadge>
}

function facts(option: Choice): string {
  const said = [
    option.ready && option.disk_bytes ? `${megabytes(option.disk_bytes)} on disk` : '',
    option.memory_bytes ? `about ${megabytes(option.memory_bytes)} of memory while in use` : '',
  ].filter(Boolean).join(', ')
  return said ? ` ${said[0].toUpperCase()}${said.slice(1)}.` : ''
}

function OptionDetails({ host, side, data, option, onPick, onChanged, onConfigureRouter }: {
  onPick: (id: string | null) => void
  host: Host
  side: Side
  data: SideChoices
  option: Choice
  onChanged: () => void
  onConfigureRouter: () => void
}) {
  // Only what the person changed: the rest follows the worker, which may learn of models after a key.
  const [edits, setEdits] = useState<Partial<Draft>>({})
  const draft: Draft = { ...draftOf(data, option), ...edits }
  const [working, setBusy] = useState<string | null>(null)
  const fresh = useVoiceFresh()
  const busy = fresh ? working : 'updating'
  const [submitted, setSubmitted] = useState(false)
  const confirmed = !isChanged(data, option, draft)
  useEffect(() => {
    if (!submitted || !fresh || working || !confirmed) return
    setSubmitted(false)
    setEdits({})
    onPick(null)
  }, [submitted, fresh, working, confirmed, onPick])
  const [error, setError] = useState<string | null>(null)
  const [report, setReport] = useState<CheckReport | null>(null)
  const alive = useRef(true)
  const { state: playing, play } = useBrowserPlayback()
  useEffect(() => {
    alive.current = true
    return () => { alive.current = false }
  }, [])

  const change = (next: Partial<Draft>) => {
    onPick(option.id)
    setSubmitted(false)
    // What a server answered says nothing of another, or of another key.
    if ('address' in next || 'keyRef' in next) setReport(null)
    setEdits((current) => ({ ...current, ...next }))
  }
  const run = async (what: string, work: () => Promise<unknown>) => {
    if (busy !== null) return
    setBusy(what)
    setError(null)
    try {
      await work()
      onChanged()
    } catch (err) {
      if (alive.current) setError(problemMessage(err))
    } finally {
      if (alive.current) setBusy(null)
    }
  }

  const offered = side === 'listening' ? liveSourcesOf(data, option) : []
  const live = offered.find((source) => source.id === draft.live)
  const size = downloadSize(option, live)
  // What the button cannot settle by itself: a worker, a key, a program, an address.
  const blocking = option.needs.filter((need) => need.kind !== 'download' && !(need.kind === 'address' && draft.address?.trim()))
  const getting = data.getting?.option === option.id ? data.getting : undefined
  const typedReady = !option.types_model || Boolean(draft.address?.trim() && draft.model?.trim())
  const canSet = blocking.length === 0 && typedReady && (!confirmed || !option.ready)
  const check = (spend?: true) => run('check', async () => {
    const answer = await choicesCheck(host.iii, {
      for: side, option: option.id, ...(spend ? { spend } : {}),
      ...(option.types_model ? typed(draft) : {}),
    })
    if (!alive.current) return
    setReport(answer)
    if (answer.sample) void play(async () => answer.sample!)
  })
  const checks = option.kind === 'service' && blocking.length === 0 && typedReadyForCheck(option, draft)

  return (
    <>
      {working || report?.sample || option.types_model || blocking.some((need) => need.kind === 'key')
        ? <span hidden data-unmount-when-left="" /> : null}
      <Facts>
        {option.goes_to ? <Fact label="Where it goes" hint={option.goes_to.says} /> : null}
        {data.cleanup && option.kind !== 'off' ? (
          <Fact label="Clean-up" hint={data.cleanup.says}>
            <Switch aria-label="Clean-up" checked={data.cleanup.on} disabled={busy !== null}
              onChange={(event) => {
                const on = event.target.checked
                void run('cleanup', () => patchConfig(host.iii, (now) => setPath(now, ['stt', 'cleanup', 'enabled'], on)))
              }} />
          </Fact>
        ) : null}
        {option.by ? <Fact label="Made by" hint={option.by.verified ? 'A verified author of the worker registry.' : 'Not verified by the worker registry.'}>
          <span className="voice-row-value">{option.by.author}</span>
        </Fact> : null}
        {option.models && option.models.length > 0 && !option.types_model ? (
          <Fact label="Model">
            <OptionSelect aria-label={`${option.name} model`} value={draft.model ?? ''} disabled={busy !== null}
              onChange={(model) => change({ model })}
              options={option.models.map((model) => ({
                value: model.id, label: model.name, description: model.trait ? TRAITS[model.trait] : undefined,
              }))} />
          </Fact>
        ) : null}
        {option.types_model ? <AddressFields host={host} side={side} option={option} draft={draft} report={report}
          disabled={busy !== null} onChange={change} /> : null}
        {side === 'reading' && option.voices === 'list' && blocking.length === 0 ? (
          <Fact label="Voice" hint="Your own voices come first.">
            <VoicePicker iii={host.iii} option={option.id} service={option.name} model={draft.model}
              value={draft.voice ?? ''} name={option.voice?.name} disabled={busy !== null}
              onChange={(voice) => change({ voice })} />
          </Fact>
        ) : null}
        {side === 'reading' && option.voices === 'type' && blocking.length === 0 ? (
          <Fact label="Voice" hint="This service does not list its voices. Type the id of one, or leave it empty for its own choice.">
            <span className="voice-choice">
              <Input aria-label={`${option.name} voice`} value={draft.voice ?? ''} disabled={busy !== null} preserveCase
                onChange={(voice) => change({ voice })} />
              {option.types_model && draft.voice?.trim() && typedReady ? (
                <ShadcnButton variant="secondary" size="sm" disabled={busy !== null} onClick={() => void play(() => voicesSample(host.iii, {
                  option: option.id, voice: draft.voice!.trim(), model: draft.model, ...typed(draft),
                }))}><Volume2 /> Hear it</ShadcnButton>
              ) : null}
            </span>
          </Fact>
        ) : null}
        {offered.length === 1 ? (
          <Fact label="Words while you speak" hint={toldOf(offered[0])}>
            <Switch aria-label="Words while you speak" checked={Boolean(live)} disabled={busy !== null}
              onChange={(event) => change({ live: event.target.checked ? offered[0].id : '' })} />
          </Fact>
        ) : null}
        {offered.length > 1 ? (
          <Fact label="Words while you speak" hint={live ? toldOf(live) : 'Off: your words come when each sentence ends.'}>
            <OptionSelect aria-label="Words while you speak" value={live?.id ?? ''} disabled={busy !== null}
              onChange={(id) => change({ live: id })}
              options={[
                { value: '', label: 'Off', description: 'Your words come when each sentence ends.' },
                ...offered.map((source) => ({ value: source.id, label: source.name, description: source.charges ?? source.says })),
              ]} />
          </Fact>
        ) : null}
      </Facts>
      <PanelBody>
        {option.memory_note ? <p className="voice-row-hint voice-warn">{option.memory_note}</p> : null}
        {getting ? <Progress getting={getting} name={option.name} busy={busy !== null}
          onCancel={() => void run('cancel', () => choicesCancel(host.iii, side))} /> : null}
        {!getting && option.needs.map((need, index) => (
          <NeedStep key={need.kind} host={host} need={need} service={option.name} first={index === 0} busy={busy}
            onConfigureRouter={onConfigureRouter}
            onAdd={(worker) => void run('worker', () => addWorker(host.iii, worker, () => alive.current))}
            onKey={(reference, isNew, keyName, provider) => run('key', async () => {
              await keepKey(host.iii, provider, reference)
              if (isNew) await noteAdded(host.iii, { key_name: keyName })
              setReport(await choicesCheck(host.iii, { for: side, option: option.id }))
            })} />
        ))}
        {report ? <Report report={report} busy={busy !== null} onProve={() => void check(true)}
          onPickModel={option.types_model ? (model) => change({ model }) : undefined} side={side} /> : null}
        {error ? <StatusPanel variant="alert" headline="That did not work" detail={error} /> : null}
        {playing.phase === 'error' ? <StatusPanel variant="alert" headline="Could not play it" detail={playing.message} /> : null}
        {!getting ? (
          <div className="voice-inline-actions">
            {canSet ? (
              <ShadcnButton disabled={busy !== null}
                onClick={() => void run('set', async () => {
                  await choicesSet(host.iii, setRequest(side, option, draft, live, size))
                  if (alive.current) setSubmitted(true)
                })}>
                {size > 0 ? <Download /> : <Check />}
                {setLabel(side, data, option, size)}
              </ShadcnButton>
            ) : null}
            {option.faster && option.ready ? (
              <ShadcnButton variant="secondary" disabled={busy !== null}
                onClick={() => void run('faster', () => choicesSet(host.iii, { ...setRequest(side, option, draft, live, size), download: true }))}>
                <Download /> Download {megabytes(option.faster.size_bytes)} to go faster
              </ShadcnButton>
            ) : null}
            {checks ? (
              <ShadcnButton variant="outline" disabled={busy !== null} onClick={() => void check()}>
                {busy === 'check' ? 'Checking…' : option.types_model ? 'Check the server' : 'Check the key'}
              </ShadcnButton>
            ) : null}
          </div>
        ) : null}
        {option.faster && option.ready ? <p className="voice-row-hint">{option.faster.says}</p> : null}
      </PanelBody>
    </>
  )
}

/** What a source of live words does, and what it costs: read before it is turned on. */
const toldOf = (source: LiveSource) => [source.says, source.charges].filter(Boolean).join(' ')

const typedReadyForCheck = (option: Choice, draft: Draft) => !option.types_model || Boolean(draft.address?.trim())

export function setLabel(side: Side, data: SideChoices, option: Choice, size: number): string {
  if (size > 0) return `Download ${megabytes(size)} and use it`
  if (option.kind === 'off') return side === 'listening' ? 'Turn listening off' : 'Turn reading aloud off'
  return data.chosen === option.id ? 'Save' : `Use ${option.name}`
}

function Progress({ getting, name, busy, onCancel }: {
  getting: NonNullable<SideChoices['getting']>; name: string; busy: boolean; onCancel: () => void
}) {
  const known = getting.total_bytes > 0
  return (
    <>
      <p className="voice-row-label" role="status">
        {known ? `Downloading ${name} · ${megabytes(getting.received_bytes)} of ${megabytes(getting.total_bytes)}` : `Downloading ${name}…`}
      </p>
      <progress className="voice-setup-progress" aria-label={`Download progress for ${name}`}
        max={getting.total_bytes || 1} value={known ? getting.received_bytes : undefined} />
      <p className="voice-row-hint">What you use now goes on working. The new one takes its place by itself when it is here.</p>
      <div className="voice-inline-actions">
        <ShadcnButton variant="ghost" disabled={busy} onClick={onCancel}>Cancel</ShadcnButton>
      </div>
    </>
  )
}

function NeedStep({ host, need, service, first, busy, onAdd, onKey, onConfigureRouter }: {
  host: Host
  need: Need
  /** Whose need it is, by its name. */
  service: string
  /** Only the first one can be done now; the others wait their turn. */
  first: boolean
  busy: string | null
  onAdd: (worker: string) => void
  onKey: (reference: string | undefined, isNew: boolean, keyName: string, provider: string) => Promise<void>
  onConfigureRouter: () => void
}) {
  const says = (
    <>
      <p className="voice-row-hint">{need.says}</p>
      {first && need.kind === 'key' && need.url ? (
        <p className="voice-row-hint">
          <a className="voice-link" href={need.url} target="_blank" rel="noreferrer">Make a key at {service}</a>
          {need.allow?.length ? ` with these switched on: ${need.allow.join(', ')}.` : null}
        </p>
      ) : null}
    </>
  )
  if (!first || need.kind === 'download' || need.kind === 'address' || need.kind === 'program') return says
  if (need.kind === 'worker') {
    return (
      <>
        {says}
        <div className="voice-inline-actions">
          {need.installed ? <span className="voice-row-label" role="status">{need.name} is starting…</span> : (
            <ShadcnButton disabled={busy !== null} onClick={() => onAdd(need.worker)}>
              <Download /> {busy === 'worker' ? `Adding ${need.name}…` : `Add ${need.name}`}
            </ShadcnButton>
          )}
        </div>
      </>
    )
  }
  const Field = host.components.SecretKeyField as ComponentType<SecretKeyFieldProps> | undefined
  if (!need.key_name || !Field) {
    return (
      <>
        {says}
        <div className="voice-inline-actions">
          <ShadcnButton variant="secondary" onClick={onConfigureRouter}>Open the providers' settings</ShadcnButton>
        </div>
      </>
    )
  }
  return <KeyStep host={host} Field={Field} keyName={need.key_name} provider={need.provider} says={says} disabled={busy !== null} onKey={onKey} />
}

function KeyStep({ host, Field, keyName, provider, says, disabled, onKey }: {
  host: Host
  Field: ComponentType<SecretKeyFieldProps>
  keyName: string
  provider: string
  says: ReactNode
  disabled: boolean
  onKey: (reference: string | undefined, isNew: boolean, keyName: string, provider: string) => Promise<void>
}) {
  const existed = useRef(true)
  useEffect(() => {
    let active = true
    void secretExists(host.iii, keyName).then((exists) => {
      if (active) existed.current = exists
    })
    return () => { active = false }
  }, [host.iii, keyName])
  return (
    <>
      {says}
      <Field name={keyName} value={undefined} consumers={['llm-router']} environment disabled={disabled}
        onChange={(reference) => onKey(reference, !existed.current, keyName, provider)} />
      <p className="voice-row-hint">The key is kept by this engine's secrets worker. The voice worker never sees it.</p>
    </>
  )
}

function AddressFields({ host, side, option, draft, report, disabled, onChange }: {
  host: Host
  side: Side
  option: Choice
  draft: Draft
  report: CheckReport | null
  disabled: boolean
  onChange: (next: Partial<Draft>) => void
}) {
  const Field = host.components.SecretKeyField as ComponentType<SecretKeyFieldProps> | undefined
  const id = useId()
  const key = keyOf(option, draft)
  return (
    <>
      <Fact label={<label htmlFor={`${id}-address`}>Address</label>} hint="A server that speaks as OpenAI's does, like https://example.com/v1.">
        <Input id={`${id}-address`} value={draft.address ?? ''} disabled={disabled} preserveCase onChange={(address) => onChange({ address, keyRef: undefined })} />
      </Fact>
      {Field ? (
        <Fact stack label="Key" hint={key.kept
          ? 'A key is kept for this address. Choose one here to use it instead.'
          : key.left ? 'The key you had is for the other address, and stays out of this one. Choose it again if this server takes it too.'
            : 'Only if the server asks for one.'}>
          <div className="voice-key-field">
            <Field name={TITLES[side].key} value={key.ref} consumers={['voice']} environment disabled={disabled}
              onChange={(keyRef) => onChange({ address: draft.address, keyRef: keyRef ?? '' })} />
            {key.kept ? (
              <ShadcnButton variant="ghost" size="sm" disabled={disabled} onClick={() => onChange({ keyRef: '' })}>
                Use no key
              </ShadcnButton>
            ) : null}
          </div>
        </Fact>
      ) : null}
      <Fact label={<label htmlFor={`${id}-model`}>Model</label>} hint={report?.models
        ? 'Pick one the server lists, below, or type its id.'
        : 'The id the server gives it. "Check the server" lists the ones it has.'}>
        <Input id={`${id}-model`} value={draft.model ?? ''} disabled={disabled} preserveCase onChange={(model) => onChange({ model })} />
      </Fact>
    </>
  )
}

const ANSWERS = { yes: { tone: 'ok', word: 'Yes' }, no: { tone: 'warn', word: 'No' }, unknown: { tone: 'off', word: 'Not known' } } as const

function Report({ report, side, busy, onProve, onPickModel }: {
  report: CheckReport
  side: Side
  busy: boolean
  onProve: () => void
  onPickModel?: (model: string) => void
}) {
  if (!report.supported) {
    return <p className="voice-row-hint">This provider has no check of its key. It is tried when it is used.</p>
  }
  const proof = report.checks.flatMap((check) => (check.state === 'unknown' && check.proof ? check.proof : [])).join(' ')
  return (
    <div className="voice-check" role="status">
      <ul className="voice-model-list" aria-label="What the key may do">
        {report.checks.map((check) => (
          <li key={check.id} className="voice-check-row">
            <span className="voice-row-text">
              <span className="voice-row-label">{check.name}</span>
              <span className="voice-row-hint">{check.says}{check.how ? ` ${check.how}` : ''}</span>
            </span>
            <StatusBadge tone={ANSWERS[check.state].tone}>{ANSWERS[check.state].word}</StatusBadge>
          </li>
        ))}
      </ul>
      {report.credits ? <p className="voice-row-hint">
        {report.credits.left.toLocaleString()} of {report.credits.limit.toLocaleString()} credits left.
      </p> : null}
      {onPickModel && report.models && report.models[side].length > 0 ? (
        <div className="voice-inline-actions">
          {report.models[side].map((model) => (
            <ShadcnButton key={model.id} variant="outline" size="sm" onClick={() => onPickModel(model.id)}>{model.name}</ShadcnButton>
          ))}
        </div>
      ) : null}
      <div className="voice-inline-actions">
        {proof ? <ShadcnButton variant="secondary" size="sm" disabled={busy} onClick={onProve}>Try it for real</ShadcnButton> : null}
        {report.manage_url ? <a className="voice-row-hint" href={report.manage_url} target="_blank" rel="noreferrer">Edit the key at the service</a> : null}
      </div>
      {proof ? <p className="voice-row-hint">{proof}</p> : null}
    </div>
  )
}
