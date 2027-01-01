/**
 * A schedule as a sentence (C5): one line to type, or the gaps of the
 * sentence to fill; the next five times on real dates, what starts with
 * them, and what it does. The same page changes a saved one.
 */

import {
  type Accessor,
  Button,
  batch,
  Card,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  iii,
  type JsonObject,
  type JsonValue,
  onCleanup,
  Page,
  Row,
  Scroll,
  Segmented,
  Sentence,
  Show,
  Text,
  TextField,
  TimePicker,
  Timestamp,
  untrack,
  usePage,
} from '@iii-dev/native-ui'
import {
  type Agents,
  type AsWhat,
  type Missed,
  type Overlap,
  type Preview,
  readAgents,
  readPreview,
  readSchedule,
  type Schedule,
  type Target,
} from '../model/api'
import { withText } from '../model/departures'
import { DRAFT, type Draft, draftText, keptDraft, readDraft } from '../model/draft'
import { say } from '../model/say'
import {
  EVERY_DAY,
  expressionOf,
  type Form,
  firstSlot,
  INTERVALS,
  moved,
  type Slot,
  sentenceOf,
  TIME,
  turnInto,
  WORKDAYS,
  whenOf,
} from '../model/sentence'
import { dateText, listText, parts, spanText, two, WEEKDAY_NAMES, WEEKDAYS, whenText, zoneText } from '../model/time'
import { codeOf, mayBeDone, nameOf, why } from '../model/words'
import { canSave, clock, FN, listing, load, now, read, schedule, toast, viewerZone } from '../store'
import { cantSave, isWide, Section, Waiting } from '../ui'

const FUNCTION = /^[A-Za-z0-9_.-]+(::[A-Za-z0-9_.-]+)+$/
/** 32 hexadecimal digits in lower case, as the worker takes an id. */
const newId = () => Array.from({ length: 32 }, () => Math.floor(Math.random() * 16).toString(16)).join('')
const PREVIEWS = 5
const sentenceCase = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

export function NewPage(props: { params: JsonObject }) {
  const id = typeof props.params.id === 'string' ? props.params.id : null
  const [editing, setEditing] = createSignal<Schedule | null>(null)
  const [error, setError] = createSignal('')
  if (id) {
    // The listing leaves out the input and the prompt.
    read(FN.get, { id }).then(
      (raw) => {
        const s = readSchedule((raw as JsonObject)?.schedule)
        if (s?.saved) setEditing(s)
        else setError('Only a schedule saved here can be changed from here.')
      },
      (e: unknown) => setError(why(e)),
    )
  }
  return (
    <Show
      when={listing() && (!id || editing())}
      fallback={
        <Page testTag="new" title={id ? 'Edit schedule' : 'New schedule'}>
          <Show when={error()} fallback={<Waiting what="the schedules" />}>
            <Text testTag="edit-error" tone="danger" padding={16}>
              {error()}
            </Text>
          </Show>
        </Page>
      }
    >
      <Editor params={props.params} schedule={editing()} />
    </Show>
  )
}

/** What the page was opened with: an hour of the week, a line, or nothing. */
function opening(params: JsonObject): Form {
  const days = Array.isArray(params.days)
    ? params.days.filter((d): d is number => Number.isInteger(d) && d !== null && Number(d) >= 0 && Number(d) < 7)
    : []
  const time = typeof params.time === 'string' && TIME.test(params.time) ? params.time : '09:00'
  return { kind: 'days', days: days.length ? days : WORKDAYS, times: [time] }
}

function Editor(props: { params: JsonObject; schedule: Schedule | null }) {
  const page = usePage()
  const s = props.schedule
  const was = untrack(() => (s ? whenOf(s, clock()) : null))
  const target = s?.target ?? null

  const [line, setLine] = createSignal(typeof props.params.line === 'string' ? props.params.line : '')
  const [form, setForm] = createSignal<Form>(was?.form ?? opening(props.params))
  const [timezone, setTimezone] = createSignal(was?.timezone ?? untrack(viewerZone))
  const [slot, setSlot] = createSignal<Slot | null>(s ? null : firstSlot(untrack(form)))
  // What an agent can run as, asked once: with nothing to offer, the page calls a function.
  const [agents, setAgents] = createSignal<Agents | null>(null)
  const [agentsError, setAgentsError] = createSignal('')
  iii.call(FN.agents, {}, { timeoutMs: 15_000 }).then(
    (raw) => setAgents(readAgents(raw)),
    (e: unknown) => setAgentsError(why(e)),
  )
  /** Why no agent can run from here, or null. */
  const noAgent = (): string | null => {
    const a = agents()
    if (agentsError()) return `Couldn’t read what an agent can run as: ${agentsError()}`
    if (!a) return null
    if (!a.harness) return 'This engine has no harness to run an agent with'
    if (!a.profiles.length && !a.models.length)
      return 'No agent profile here names a model, and no model can call functions: add one to run an agent'
    return null
  }
  const oldAgent = target?.kind === 'agent' ? target : null
  const [chosenAs, setAs] = createSignal<AsWhat | null>(
    oldAgent?.profile ? { profile: oldAgent.profile } : oldAgent?.model ? { model: oldAgent.model } : null,
  )
  /** What it runs as: the one picked, else the last one used, else the first offered. */
  const runsAs = (): AsWhat | null => {
    const a = agents()
    const offered = (w: AsWhat) =>
      'profile' in w ? a?.profiles.some((p) => p.id === w.profile) : a?.models.some((m) => m.id === w.model)
    const picked = chosenAs()
    if (picked) return picked
    if (!a) return null
    if (a.last && offered(a.last)) return a.last
    const [profile] = a.profiles
    const [model] = a.models
    return profile ? { profile: profile.id } : model ? { model: model.id } : null
  }
  /** Whether a new chat needs it: one that goes on in a chat somebody chose has its model there. */
  const needsAs = () => !oldAgent?.sessionId && !oldAgent?.harness
  const [runsAgentChosen, setRunsAgent] = createSignal<boolean | null>(target ? target.kind === 'agent' : null)
  /** Running an agent is the first choice, when one can run here. */
  const runsAgent = () => runsAgentChosen() ?? !(agentsError() || noAgent())
  const [prompt, setPrompt] = createSignal(target?.kind === 'agent' ? (target.prompt ?? '') : '')
  const [fn, setFn] = createSignal(target?.kind === 'function' ? target.fn : '')
  const firstInput =
    target?.kind === 'function' && target.input !== undefined && target.input !== null
      ? JSON.stringify(target.input, null, 2)
      : ''
  const [input, setInput] = createSignal(firstInput)
  const [name, setName] = createSignal(s ? nameOf(s) : '')
  const [missed, setMissed] = createSignal<Missed>(s?.saved?.missed ?? 'skip')
  const [overlap, setOverlap] = createSignal<Overlap>(s?.saved?.overlap ?? 'skip')
  const [saving, setSaving] = createSignal(false)
  // An id of this form's own: saved again after an answer that was lost, it makes no second schedule.
  let madeAs = s ? null : newId()

  // ── The typed line ──
  const zones = createMemo(() => [
    ...new Set([viewerZone(), ...(listing()?.schedules ?? []).flatMap((x) => [x.timezone])]),
  ])
  const heard = createMemo(() => (line().trim() ? say(line(), clock(), Date.now(), zones()) : null))
  const hear = (text: string) => {
    setLine(text)
    const said = heard()
    // Not understood: the reason is under the line, and the gaps stay as they are.
    if (!said || 'why' in said) return
    setForm(said.form)
    if (said.timezone) setTimezone(said.timezone)
    // The card of what the sentence set stays open, so it can be changed from there (weekdays after "every day").
    setSlot(firstSlot(said.form))
    if (said.task === undefined) return
    if (FUNCTION.test(said.task)) {
      setRunsAgent(false)
      setFn(said.task)
    } else {
      setRunsAgent(true)
      setPrompt(sentenceCase(said.task))
    }
  }
  if (line()) hear(line())

  // ── What was typed, kept until it is saved: a host closes a page without asking ──
  const opened = untrack(() => JSON.stringify(draftOf('')))
  /** Whether anything differs from how the page opened. */
  const typed = () => JSON.stringify(draftOf('')) !== opened
  function draftOf(id: string): Draft {
    return {
      id,
      line: line(),
      form: form(),
      timezone: timezone(),
      runsAgent: runsAgentChosen(),
      as: chosenAs(),
      prompt: prompt(),
      fn: fn(),
      input: input(),
      name: name(),
      missed: missed(),
      overlap: overlap(),
    }
  }
  /** A schedule begun before and left, offered until it is taken or dropped. */
  const [offered, setOffered] = createSignal<Draft | null>(null)
  /** Whether what is typed is kept: once nothing is offered, and until it is saved. */
  const [keeping, setKeeping] = createSignal(false)
  if (!s)
    iii.storage.get(DRAFT).then(
      (raw) => {
        const d = readDraft(raw)
        if (d && !typed()) setOffered(d)
        else setKeeping(true)
      },
      () => setKeeping(true),
    )
  const takeDraft = (d: Draft) => {
    setOffered(null)
    madeAs = d.id
    batch(() => {
      setLine(d.line)
      setForm(d.form)
      setTimezone(d.timezone)
      setRunsAgent(d.runsAgent)
      setAs(d.as)
      setPrompt(d.prompt)
      setFn(d.fn)
      setInput(d.input)
      setName(d.name)
      setMissed(d.missed)
      setOverlap(d.overlap)
      setSlot(firstSlot(d.form))
      setKeeping(true)
    })
  }
  const dropDraft = () => {
    setOffered(null)
    void iii.storage.remove(DRAFT).catch(() => undefined)
    setKeeping(true)
  }
  createEffect(() => {
    // Typing over the offer begins another one.
    if (offered() && typed()) dropDraft()
  })
  createEffect(() => {
    if (!keeping() || madeAs === null) return
    const now = typed() ? keptDraft(draftOf(madeAs)) : null
    void (now ? iii.storage.set(DRAFT, now) : iii.storage.remove(DRAFT)).catch(() => undefined)
  })

  // ── What the form says, and the worker's answer to it ──
  const written = createMemo(() => expressionOf(form()))
  const asked = createMemo(() => {
    const w = written()
    return 'expression' in w ? `${w.expression}\n${timezone()}` : null
  })
  const [preview, setPreview] = createSignal<Preview | null>(null)
  const [refused, setRefused] = createSignal('')
  /** A few minutes later nothing else starts: checked, not supposed. */
  const [freer, setFreer] = createSignal<Form | null>(null)

  createEffect(() => {
    const key = asked()
    setRefused('')
    setFreer(null)
    if (key === null) return setPreview(null)
    const [expression, zone] = key.split('\n')
    const now = untrack(form)
    let live = true
    const ask = (e: string) =>
      read(FN.preview, { expression: e, timezone: zone, count: PREVIEWS, ...(s ? { except: s.id } : {}) }).then(
        readPreview,
      )
    const timer = setTimeout(() => {
      ask(expression).then(
        async (p) => {
          if (!live) return
          setPreview(p)
          if (!p.clashes.length) return
          const later = moved(now, 5)
          const e = later && expressionOf(later)
          if (!e || 'error' in e) return
          const other = await ask(e.expression).catch(() => null)
          if (live && other?.fires.length && !other.clashes.length) setFreer(later)
        },
        (e: unknown) => {
          if (!live) return
          setPreview(null)
          setRefused(why(e))
        },
      )
      // A wheel that turns sends many times: one question when it rests.
    }, 200)
    onCleanup(() => {
      live = false
      clearTimeout(timer)
    })
  })

  const clashes = () => [...new Map((preview()?.clashes ?? []).map((c) => [c.id, c])).values()]
  const withWhom = () => {
    const known = clashes()
      .map((c) => schedule(c.id))
      .filter((x): x is Schedule => !!x)
    return known.length === clashes().length ? withText(known) : listText(clashes().map((c) => c.name ?? 'another'))
  }
  /** When they first start together, if that is past the runs listed. */
  const firstClash = () => {
    const p = preview()
    const first = Math.min(...clashes().map((c) => c.at))
    const last = p?.fires[p.fires.length - 1]
    if (!p || !Number.isFinite(first) || last === undefined || first <= last) return ''
    return `, first ${whenText(clock(), first, now())
      .replace(/^(\d)/, 'on $1')
      .replace(/^([A-Z][a-z]{2} \d)/, 'on $1')}`
  }
  const noClash = () => {
    const p = preview()
    return !!p?.fires.length && p.perDay < 24 && !clashes().length
  }

  // ── What it does ──
  const given = createMemo((): { value: JsonValue } | { error: string } => {
    const text = input().trim()
    if (!text) return { value: {} }
    try {
      return { value: JSON.parse(text) as JsonValue }
    } catch {
      return { error: 'This is not JSON' }
    }
  })
  const shortName = () => {
    const text = runsAgent() ? prompt().trim().split('\n')[0] : fn().trim()
    return text.length > 60 ? `${text.slice(0, 57).trimEnd()}…` : text
  }
  const payloadTarget = (): JsonObject => {
    if (runsAgent()) {
      const as = runsAs()
      return {
        agent: {
          prompt: prompt().trim(),
          ...(oldAgent?.sessionId ? { session_id: oldAgent.sessionId } : {}),
          ...(oldAgent?.eachRun ? { each_run: oldAgent.eachRun } : {}),
          ...(oldAgent?.quiet ? { quiet: true } : {}),
          // Another harness's agent keeps its own model: the ones offered here are iii's.
          ...(oldAgent?.harness
            ? { harness: oldAgent.harness, ...(oldAgent.model ? { model: oldAgent.model } : {}) }
            : (as ?? {})),
        },
      }
    }
    const old = target?.kind === 'function' && target.fn === fn().trim() ? target : null
    const g = given()
    return {
      function_id: fn().trim(),
      ...(old?.namespace ? { namespace: old.namespace } : {}),
      input: 'value' in g ? g.value : {},
    }
  }
  const sameTarget = () => {
    if (!target || runsAgent() !== (target.kind === 'agent')) return false
    if (target.kind === 'agent') {
      const as = runsAs()
      const sameAs =
        (as && 'profile' in as ? as.profile : null) === target.profile &&
        (as && 'model' in as ? as.model : null) === target.model
      return prompt().trim() === (target.prompt ?? '').trim() && (sameAs || !needsAs())
    }
    return fn().trim() === target.fn && input() === firstInput
  }

  /**
   * Whether the times are the ones saved: a change of anything else saves
   * none, so what the preview says of them (a one-off that ran has no fire
   * ahead) does not stop it.
   */
  const timesKept = createMemo(() => {
    const w = written()
    if (!s?.saved || 'error' in w) return false
    if (w.expression === s.expression && timezone() === s.timezone) return true
    return !!was && JSON.stringify(was.form) === JSON.stringify(form()) && was.timezone === timezone()
  })

  /** What is still missing, the first thing first; null when it can be saved. */
  const missing = createMemo((): string | null => {
    const w = written()
    if ('error' in w) return w.error
    if (refused() && !timesKept()) return refused()
    if (preview() && !preview()?.fires.length && !timesKept()) return 'This time has already passed'
    if (runsAgent() && !prompt().trim()) return 'Say what the agent should do'
    if (runsAgent() && needsAs() && noAgent()) return noAgent()
    if (runsAgent() && needsAs() && !runsAs())
      return agents() ? 'Choose what the agent runs as' : 'Reading what an agent can run as'
    if (!runsAgent() && !FUNCTION.test(fn().trim())) return 'Give the function’s id, like billing::run'
    const g = given()
    if (!runsAgent() && 'error' in g) return 'The input is not JSON'
    if (s && !name().trim()) return 'Give it a name'
    return null
  })

  const save = async () => {
    const w = written()
    if (missing() || saving() || 'error' in w) return
    setSaving(true)
    try {
      const payload: JsonObject = s?.saved ? { id: s.id, revision: s.saved.revision } : { created_by: 'iii app' }
      const label = name().trim() || shortName()
      // Reading it in words can write the same times another way: left alone, it stays as it was.
      if (!timesKept()) Object.assign(payload, { expression: w.expression, timezone: timezone() })
      if (label !== s?.name) payload.name = label
      // An agent's schedule stays under its check for as long as what it calls does not change.
      if (!sameTarget()) payload.target = payloadTarget()
      if (missed() !== (s?.saved?.missed ?? 'skip')) payload.missed = missed()
      if (overlap() !== (s?.saved?.overlap ?? 'skip')) payload.overlap = overlap()
      const answer = madeAs === null ? await iii.call<JsonObject>(FN.update, payload) : await create(madeAs, payload)
      const saved = readSchedule(answer?.schedule)
      const next = preview()?.fires[0]
      if (answer?.durable !== true)
        toast(`${label} is saved in memory only: it is gone when the state worker stops`, 'error')
      else
        toast(
          s
            ? `Saved ${label}`
            : next
              ? `${label} runs ${whenText(clock(), next, Date.now()).replace(/^T/, 't')}`
              : `Saved ${label}`,
          'success',
        )
      if (madeAs !== null) {
        setKeeping(false)
        void iii.storage.remove(DRAFT).catch(() => undefined)
      }
      page.pop(saved ? { id: saved.id } : null)
    } catch (e) {
      if (!mayBeDone(e)) toast(`Couldn’t save it: ${why(e)}`, 'error')
      else if (madeAs)
        toast('The engine did not say whether it was saved. Saving again does not make a second one', 'error')
      else toast('The engine did not say whether it was saved. Look at the schedule before you save again', 'error')
      void load()
    } finally {
      setSaving(false)
    }
  }

  /** Makes it under the form's id; one made under it by a save whose answer was lost takes what the form says now. */
  const create = async (id: string, payload: JsonObject): Promise<JsonObject> => {
    try {
      return await iii.call<JsonObject>(FN.create, { id, ...payload })
    } catch (e) {
      if (codeOf(e) !== 'ALREADY_EXISTS') throw e
      const w = written()
      const whole: JsonObject = {
        id,
        name: name().trim() || shortName(),
        target: payloadTarget(),
        missed: missed(),
        overlap: overlap(),
        ...('expression' in w ? { expression: w.expression, timezone: timezone() } : {}),
      }
      return await iii.call<JsonObject>(FN.update, whole)
    }
  }

  const year = () => parts(clock(), Date.now()).year
  const turn = (kind: Form['kind']) => {
    setForm(turnInto(kind, form(), clock(), Date.now()))
    setSlot(firstSlot(form()))
  }

  return (
    <Page
      testTag="new"
      title={s ? 'Edit schedule' : 'New schedule'}
      subtitle={s ? nameOf(s) : null}
      bottom={
        <Column gap={6} padding={[10, 16]} testTag="save-bar">
          <Text
            role="small"
            tone={cantSave() ? 'warning' : 'muted'}
            testTag="missing"
            visible={!!(cantSave() ?? missing())}
          >
            {cantSave() ?? missing() ?? ''}
          </Text>
          <Text role="small" tone="warning" testTag="volatile" visible={!cantSave() && listing()?.durable === false}>
            The state worker here keeps nothing on disk: this schedule is gone when it stops.
          </Text>
          <Button
            testTag="save"
            kind="primary"
            alignSelf="stretch"
            loading={saving()}
            enabled={canSave() && !missing() && !saving()}
            onPress={() => void save()}
          >
            {s ? 'Save' : 'Create schedule'}
          </Button>
        </Column>
      }
    >
      <Scroll weight={1}>
        <Column gap={22} padding={16}>
          <Show when={offered()}>
            <Card testTag="draft" gap={10}>
              <Text role="strong">Continue the schedule you began?</Text>
              <Text role="small" tone="muted" maxLines={2}>
                {draftText(offered() as Draft)}
              </Text>
              <Row gap={8}>
                <Button testTag="draft-continue" kind="primary" small onPress={() => takeDraft(offered() as Draft)}>
                  Continue
                </Button>
                <Button testTag="draft-drop" kind="outline" small onPress={dropDraft}>
                  Start over
                </Button>
              </Row>
            </Card>
          </Show>
          <Show when={!s}>
            <Section title="SAY IT">
              <TextField
                testTag="line"
                value={line()}
                onChange={hear}
                placeholder="weekdays at 9, summarise open PRs"
                leadingIcon="sparkles"
                clearable
                hint={heard() && 'why' in (heard() as object) ? (heard() as { why: string }).why : null}
              />
            </Section>
          </Show>

          <Column gap={14}>
            <Sentence
              testTag="sentence"
              role="display"
              parts={sentenceOf(form(), timezone(), year())}
              active={slot()}
              onSelect={(id: string) => setSlot((open) => (open === id ? null : (id as Slot)))}
            />
            <Show when={slot()}>
              <Card gap={12} testTag="editor">
                <SlotEditor
                  slot={slot() as Slot}
                  form={form()}
                  timezone={timezone()}
                  onForm={setForm}
                  onZone={setTimezone}
                  year={year()}
                />
              </Card>
            </Show>
            <Row gap={8} wrap testTag="kinds">
              <Chip testTag="kind:days" selected={form().kind === 'days'} onPress={() => turn('days')}>
                On days
              </Chip>
              <Chip testTag="kind:every" selected={form().kind === 'every'} onPress={() => turn('every')}>
                Every so often
              </Chip>
              <Chip testTag="kind:once" selected={form().kind === 'once'} onPress={() => turn('once')}>
                Once
              </Chip>
              <Chip
                testTag="kind:expression"
                selected={form().kind === 'expression'}
                onPress={() => turn('expression')}
              >
                Expression
              </Chip>
            </Row>
          </Column>

          <Section
            title="NEXT RUNS"
            code
            testTag="next-runs"
            aside={
              'expression' in written() ? `${(written() as { expression: string }).expression} · ${timezone()}` : null
            }
          >
            <Show when={refused() && !timesKept()}>
              <Text testTag="refused" tone="danger">
                {refused()}
              </Text>
            </Show>
            <Show when={preview()?.fires.length}>
              <Row gap={6} align="stretch" wrap={fitting() === 0} testTag="next-days">
                <For each={(preview()?.fires ?? []).slice(0, fitting() || undefined)}>
                  {(at, i) => <Day at={at} index={i()} shared={fitting() !== 0} />}
                </For>
              </Row>
            </Show>
            <Show when={timezone() !== clock().timezone && preview()?.fires.length}>
              <Text role="small" tone="muted" testTag="on-my-clock">
                {`Shown in ${zoneText(clock().timezone)} time.`}
              </Text>
            </Show>
            <Show when={clashes().length}>
              <Text tone="warning" testTag="clashes">
                {`Starts together with ${withWhom()}${firstClash()}.${freer() ? ' Five minutes later nothing else starts.' : ''}`}
              </Text>
              <Show when={freer()}>
                {(later: Accessor<Form>) => (
                  <Button testTag="five-later" kind="outline" small alignSelf="start" onPress={() => setForm(later())}>
                    Start five minutes later
                  </Button>
                )}
              </Show>
            </Show>
            <Show when={noClash()}>
              <Text tone="muted" testTag="no-clash">
                Nothing else starts at this time.
              </Text>
            </Show>
          </Section>

          <Section title="THEN">
            <Segmented
              testTag="does"
              options={['Run an agent', 'Call a function']}
              selected={runsAgent() ? 0 : 1}
              onSelect={(i: number) => setRunsAgent(i === 0)}
            />
            <Show
              when={runsAgent()}
              fallback={
                <Column gap={10}>
                  <TextField
                    testTag="function"
                    label="Function"
                    value={fn()}
                    onChange={setFn}
                    mono
                    autocorrect={false}
                    placeholder="billing::run"
                  />
                  <TextField
                    testTag="input"
                    label="Input"
                    value={input()}
                    onChange={setInput}
                    mono
                    autocorrect={false}
                    lines={3}
                    placeholder="{ }"
                    error={'error' in given() ? (given() as { error: string }).error : null}
                  />
                </Column>
              }
            >
              <Column gap={10}>
                <TextField
                  testTag="prompt"
                  label="What it should do"
                  value={prompt()}
                  onChange={setPrompt}
                  lines={3}
                  placeholder="Summarise open PRs"
                  hint={agentHint(target)}
                />
                <Show when={needsAs() && agents() && !noAgent()}>
                  <Column gap={6} testTag="runs-as">
                    <Text role="small" tone="muted">
                      As
                    </Text>
                    <Row gap={8} wrap>
                      <For each={agents()?.profiles ?? []}>
                        {(p) => (
                          <Chip
                            testTag={`as:profile:${p.id}`}
                            selected={(runsAs() as { profile?: string } | null)?.profile === p.id}
                            onPress={() => setAs({ profile: p.id })}
                          >
                            {p.name}
                          </Chip>
                        )}
                      </For>
                      <For each={agents()?.models ?? []}>
                        {(m) => (
                          <Chip
                            testTag={`as:model:${m.id}`}
                            selected={(runsAs() as { model?: string } | null)?.model === m.id}
                            onPress={() => setAs({ model: m.id })}
                          >
                            {m.name}
                          </Chip>
                        )}
                      </For>
                    </Row>
                  </Column>
                </Show>
              </Column>
            </Show>
            <Text role="small" tone="muted" testTag="no-agent" visible={!runsAgent() && !!noAgent()}>
              {noAgent() ?? ''}
            </Text>
            <TextField
              testTag="name"
              label="Name"
              value={name()}
              onChange={setName}
              placeholder={shortName() || 'What to call it'}
            />
          </Section>

          <Section title="IF THE ENGINE WAS OFF">
            <Segmented
              testTag="missed"
              options={['Skip it', 'Run once on return']}
              selected={missed() === 'skip' ? 0 : 1}
              onSelect={(i: number) => setMissed(i === 0 ? 'skip' : 'run_once')}
            />
          </Section>
          <Section title="IF IT IS STILL RUNNING">
            <Segmented
              testTag="overlap"
              options={['Skip the next', 'Let it wait']}
              selected={overlap() === 'skip' ? 0 : 1}
              onSelect={(i: number) => setOverlap(i === 0 ? 'skip' : 'queue')}
            />
          </Section>
        </Column>
      </Scroll>
    </Page>
  )
}

const agentHint = (target: Target | null) => {
  if (target?.kind === 'agent' && target.sessionId) return 'In the chat it already has.'
  if (target?.kind === 'agent' && target.eachRun === 'fresh_session')
    return 'In the same chat, with a fresh session each run.'
  if (target?.kind === 'agent' && target.eachRun === 'new_chat') return 'In a new chat for each run.'
  return 'In a chat of its own, that each run goes on with.'
}

/** One of the next times: the day of the week, the date, the time. */
/** The narrowest a next run's card reads at ("Wed", "23", "09:00"), and the gap and the page's padding around them. */
const DAY_CARD = 64
const DAY_GAP = 6
const PAGE_PADDING = 16

/**
 * How many next runs go side by side, sharing the row: all of them in a wide window, as many as fit the page's width
 * in a compact one, and 0 when the host doesn't say its width (each card keeps its own, and they wrap).
 */
function fitting(): number {
  if (isWide()) return Number.POSITIVE_INFINITY
  const width = iii.env.width
  if (!width) return 0
  return Math.max(1, Math.floor((width - 2 * PAGE_PADDING + DAY_GAP) / (DAY_CARD + DAY_GAP)))
}

function Day(props: { at: number; index: number; shared: boolean }) {
  const p = () => parts(clock(), props.at)
  return (
    <Card weight={props.shared ? 1 : 0} gap={2} testTag={`next-day:${props.index}`}>
      <Text role="small" tone="muted" align="center">
        {WEEKDAYS[p().weekday]}
      </Text>
      <Text role="strong" align="center" a11yLabel={dateText(clock(), props.at, Date.now())}>
        {String(p().day)}
      </Text>
      <Timestamp at={props.at} style="time" role="codeSmall" alignSelf="center" />
    </Card>
  )
}

/** What opens under the sentence for the gap that was tapped. */
function SlotEditor(props: {
  slot: Slot
  form: Form
  timezone: string
  year: number
  onForm: (form: Form) => void
  onZone: (timezone: string) => void
}) {
  const days = () => (props.form.kind === 'days' ? props.form.days : [])
  const flip = (d: number) => {
    if (props.form.kind !== 'days') return
    const next = days().includes(d) ? days().filter((x) => x !== d) : [...days(), d].sort((a, b) => a - b)
    // The last one stays: a schedule on no day is none.
    if (next.length) props.onForm({ ...props.form, days: next })
  }
  const setDays = (list: readonly number[]) => props.form.kind === 'days' && props.onForm({ ...props.form, days: list })
  const is = (list: readonly number[]) => days().join() === list.join()

  const times = () =>
    props.form.kind === 'days' ? props.form.times : props.form.kind === 'once' ? [props.form.time] : []
  const [which, setWhich] = createSignal(0)
  const at = () => Math.min(which(), times().length - 1)
  const setTime = (value: string) => {
    const f = props.form
    if (f.kind === 'once') return props.onForm({ ...f, time: value })
    if (f.kind !== 'days') return
    const next = f.times.map((t, i) => (i === at() ? value : t))
    const sorted = [...new Set(next)].sort()
    props.onForm({ ...f, times: sorted })
    setWhich(sorted.indexOf(value))
  }
  const addTime = () => {
    const f = props.form
    if (f.kind !== 'days') return
    // The same minutes an hour later, which one expression can say with the others.
    const [hour, minute] = f.times[f.times.length - 1].split(':').map(Number)
    for (let i = 1; i < 24; i++) {
      const time = `${two((hour + i) % 24)}:${two(minute)}`
      if (f.times.includes(time)) continue
      const sorted = [...f.times, time].sort()
      props.onForm({ ...f, times: sorted })
      setWhich(sorted.indexOf(time))
      return
    }
  }
  const dropTime = () => {
    const f = props.form
    if (f.kind === 'days' && f.times.length > 1) props.onForm({ ...f, times: f.times.filter((_, i) => i !== at()) })
  }

  const zones = () => [
    ...new Set([viewerZone(), 'UTC', props.timezone, ...(listing()?.schedules ?? []).map((s) => s.timezone)]),
  ]
  const [other, setOther] = createSignal('')
  const today = () => {
    const p = parts(clock(), Date.now())
    return `${p.year}-${two(p.month)}-${two(p.day)}`
  }

  return (
    <Column gap={12}>
      <Show when={props.slot === 'days'}>
        <Row gap={6}>
          <For each={EVERY_DAY}>
            {(d) => (
              <Button
                testTag={`day:${d}`}
                weight={1}
                small
                kind={days().includes(d) ? 'primary' : 'outline'}
                a11yLabel={`${WEEKDAY_NAMES[d]}, ${days().includes(d) ? 'on' : 'off'}`}
                onPress={() => flip(d)}
              >
                {WEEKDAYS[d][0]}
              </Button>
            )}
          </For>
        </Row>
        <Row gap={8} wrap>
          <Chip testTag="weekdays" selected={is(WORKDAYS)} onPress={() => setDays(WORKDAYS)}>
            Weekdays
          </Chip>
          <Chip testTag="every-day" selected={is(EVERY_DAY)} onPress={() => setDays(EVERY_DAY)}>
            Every day
          </Chip>
          <Chip testTag="weekend" selected={is([5, 6])} onPress={() => setDays([5, 6])}>
            Weekends
          </Chip>
        </Row>
      </Show>
      <Show when={props.slot === 'every'}>
        <Row gap={8} wrap>
          <For each={INTERVALS}>
            {(every) => (
              <Chip
                testTag={`every:${every}`}
                selected={props.form.kind === 'every' && props.form.every === every}
                onPress={() => props.onForm({ kind: 'every', every })}
              >
                {spanText(every) ?? ''}
              </Chip>
            )}
          </For>
        </Row>
      </Show>
      <Show when={props.slot === 'time'}>
        <Show when={props.form.kind === 'days'}>
          <Row gap={8} wrap>
            <For each={times()}>
              {(t, i) => (
                <Chip testTag={`time:${t}`} selected={i() === at()} onPress={() => setWhich(i())}>
                  {t}
                </Chip>
              )}
            </For>
            <Button testTag="add-time" kind="ghost" small icon="plus" onPress={addTime}>
              Another time
            </Button>
            <Button testTag="drop-time" kind="ghost" small visible={times().length > 1} onPress={dropTime}>
              {`Without ${times()[at()] ?? ''}`}
            </Button>
          </Row>
        </Show>
        <TimePicker testTag="time-picker" kind="time" value={times()[at()] ?? null} onChange={setTime} />
      </Show>
      <Show when={props.slot === 'date'}>
        <TimePicker
          testTag="date-picker"
          kind="date"
          min={today()}
          value={props.form.kind === 'once' ? props.form.date : null}
          onChange={(date: string) => props.form.kind === 'once' && props.onForm({ ...props.form, date })}
        />
      </Show>
      <Show when={props.slot === 'expression'}>
        <TextField
          testTag="expression-field"
          label="Cron expression"
          mono
          autocorrect={false}
          value={props.form.kind === 'expression' ? props.form.expression : ''}
          onChange={(expression: string) => props.onForm({ kind: 'expression', expression })}
          hint="Second, minute, hour, day, month, weekday, and a year if you like. Write weekdays by name: Mon-Fri."
        />
      </Show>
      <Show when={props.slot === 'zone'}>
        <Row gap={8} wrap>
          <For each={zones()}>
            {(zone) => (
              <Chip testTag={`zone:${zone}`} selected={zone === props.timezone} onPress={() => props.onZone(zone)}>
                {zone === viewerZone() ? `${zoneText(zone)}, here` : zoneText(zone)}
              </Chip>
            )}
          </For>
        </Row>
        <Row gap={8} align="end">
          <TextField
            testTag="other-zone"
            weight={1}
            label="Another"
            mono
            autocorrect={false}
            value={other()}
            onChange={setOther}
            onSubmit={() => other().trim() && props.onZone(other().trim())}
            placeholder="Europe/Lisbon"
          />
          <Button
            testTag="use-zone"
            kind="outline"
            enabled={!!other().trim()}
            onPress={() => props.onZone(other().trim())}
          >
            Use
          </Button>
        </Row>
      </Show>
    </Column>
  )
}
