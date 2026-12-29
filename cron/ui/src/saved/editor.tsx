import {
  Button,
  ConfirmDialog,
  type Host,
  Input,
  SegmentedControl,
  Selector,
  ShadcnDialog,
  ShadcnDialogContent,
  ShadcnDialogDescription,
  ShadcnDialogFooter,
  ShadcnDialogTitle,
  Skeleton,
  StatusPanel,
  Switch,
} from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useId, useRef, useState } from 'react'
import { Field, TextArea } from '../components'
import { chatToOpen, readSchedules, viewerTimezone } from '../lib/schedules'
import type { Editing } from '.'
import { asRecord, type Choices, PROFILES, useChatTitles, useChoices, withCurrent } from './choices'
import {
  type Before,
  createRequest,
  type Draft,
  draftOf,
  INTERVALS,
  intervalLabel,
  type Mode,
  newDraft,
  newId,
  problemOf,
  rebased,
  timesFor,
  updateRequest,
  withMode,
} from './draft'
import { OnlyIf } from './only-if'

const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']
const MODES: { value: Mode; label: string; icon: false }[] = [
  { value: 'fixed', label: 'At a time', icon: false },
  { value: 'once', label: 'Once', icon: false },
  { value: 'interval', label: 'Every interval', icon: false },
  { value: 'expression', label: 'Expression', icon: false },
]
const TIMEZONES: readonly string[] = ['UTC', ...(Intl.supportedValuesOf?.('timeZone') ?? [])]

/** A schedule as it is saved, with its times on its own clock: the worker writes them on the reader's where it can. */
async function readBefore(host: Host, id: string): Promise<Before> {
  const get = async (viewer_timezone: string) =>
    asRecord(asRecord(await host.iii.call('cron::schedules::get', { id, viewer_timezone }))?.schedule)
  const viewer = viewerTimezone()
  let row = await get(viewer)
  if (typeof row?.timezone === 'string' && row.timezone !== viewer) row = await get(row.timezone)
  const [schedule] = readSchedules({ schedules: [row] })
  if (!row || !schedule) throw new Error('The schedule could not be read.')
  const agent = asRecord(asRecord(row.target)?.agent)
  const revision = typeof row.revision === 'number' ? row.revision : undefined
  return { schedule, revision, agent, draft: draftOf(schedule, agent, Date.now()) }
}

/** Whether what it runs as was chosen for a harness it is not in `now`. */
const leftBehind = (draft: Draft, since: Draft, now: Draft, typed?: ReadonlySet<keyof Draft>): boolean =>
  now.harness !== since.harness && (draft.runsAs !== since.runsAs || Boolean(typed?.has('runsAs')))

/**
 * The draft with what the worker says of its expression: one time is saved so
 * that it isn't lost. Asked only for times it was not asked about `before`: the
 * worker refuses to look at ones that are over, which may still be saved.
 */
async function asOneTime(host: Host, draft: Draft, before: readonly Draft[]): Promise<Draft> {
  if (draft.mode !== 'expression') return draft
  const { expression, timezone } = timesFor(draft)
  const known = before.find((one) => one.expression.trim() === expression && one.timezone === timezone)
  if (known) return { ...draft, once: known.once }
  const seen = asRecord(await host.iii.call('cron::schedules::preview', { expression, timezone, count: 1 }))
  return { ...draft, once: asRecord(seen?.description)?.kind === 'once' }
}

export function ScheduleEditor({
  host,
  editing,
  conversationId,
  onClose,
  onSaved,
  setDirty,
}: {
  host: Host
  editing: Editing
  conversationId?: string | null
  onClose: () => void
  onSaved: () => void
  setDirty?: (dirty: boolean | string) => void
}) {
  const id = 'id' in editing ? editing.id : undefined
  const [before, setBefore] = useState<Before>()
  const [draft, setDraft] = useState<Draft | null>(() =>
    'id' in editing ? null : newDraft(viewerTimezone(), Date.now(), editing.from),
  )
  /** The draft before anybody typed: what differs from it is theirs to lose. */
  const [untouched, setUntouched] = useState(draft)
  // Of this opening: pressed twice, or again after a lost answer, it makes one schedule.
  const [createId] = useState(newId)
  /** What was sent to make it, the first one first: any of them may have got through. */
  const tried = useRef<Draft[]>([])
  /** What was edited since the first of them, also when it is as it was there again. */
  const typed = useRef(new Set<keyof Draft>())
  const [saving, setSaving] = useState(false)
  const [discarding, setDiscarding] = useState(false)
  const [problem, setProblem] = useState<string>()
  const choices = useChoices(host, (runsAs) => {
    if (id !== undefined) return
    const choose = (current: Draft | null) => current && { ...current, runsAs: current.runsAs || runsAs }
    setDraft(choose)
    setUntouched(choose)
  })

  const [attempt, setAttempt] = useState(0)
  // attempt: read again after a read that failed.
  useEffect(() => {
    if (id === undefined) return
    let current = true
    readBefore(host, id).then(
      (read) => {
        if (!current) return
        setBefore(read)
        setDraft(read.draft)
        setUntouched(read.draft)
      },
      (error) => current && setProblem(errorMessage(error)),
    )
    return () => {
      current = false
    }
  }, [host, id, attempt])

  const dirty = JSON.stringify(draft) !== JSON.stringify(untouched)
  useEffect(() => {
    setDirty?.(dirty && 'the schedule')
    return () => setDirty?.(false)
  }, [setDirty, dirty])
  const leave = () => {
    if (saving) return
    if (dirty) setDiscarding(true)
    else onClose()
  }

  const startsAgent = id === undefined || before?.agent !== undefined
  const change = (over: Partial<Draft>) => {
    // What is typed now would not be in the save, which closes the editor.
    if (saving) return
    // Another type of times brings the whole draft: what differs is what was edited.
    if (draft && tried.current.length > 0)
      for (const key of Object.keys(over) as (keyof Draft)[]) if (over[key] !== draft[key]) typed.current.add(key)
    setProblem(undefined)
    setDraft((current) => current && { ...current, ...over })
  }

  const update = async (next: Draft, since: Before) => {
    const request = updateRequest(next, since)
    if (request) await host.iii.call('cron::schedules::update', request)
  }
  /** Shows the schedule as it is `now`, with what was typed here, and says so. */
  const settle = (now: Before, mine: Draft, left: boolean): string => {
    setBefore(now)
    setDraft(mine)
    setUntouched(now.draft)
    return left
      ? 'It was moved to another harness meanwhile, and the model or profile you chose is not for that one. This is how it is now, with what else you changed.'
      : 'It was changed somewhere else meanwhile. This is how it is now, with what you changed. Save again to keep that.'
  }
  /** Saves the draft, or answers what has to be decided first. */
  const send = async (next: Draft): Promise<string | undefined> => {
    if (!before) {
      tried.current.push(next)
      try {
        await host.iii.call('cron::schedules::create', createRequest(next, createId))
      } catch (error) {
        if (errorCode(error) !== 'ALREADY_EXISTS') throw error
        // A save whose answer was lost made it. Only what was typed since the
        // one that got through is new. Is it like none of them, somebody else
        // changed it.
        const now = await readBefore(host, createId)
        const saved = [...tried.current].reverse().find((sent) => !updateRequest(sent, now))
        const since = saved ?? tried.current[0] ?? next
        const edited = saved ? undefined : typed.current
        const mine = rebased(next, since, now.draft, edited)
        const left = leftBehind(next, since, now.draft, edited)
        if (!saved || left) return settle(now, mine, left)
        await update(mine, now)
      }
      return undefined
    }
    try {
      await update(next, before)
    } catch (error) {
      if (errorCode(error) !== 'REVISION_CONFLICT') throw error
      const now = await readBefore(host, before.schedule.id)
      const mine = rebased(next, before.draft, now.draft)
      const left = leftBehind(next, before.draft, now.draft)
      // Changed by this very draft, when only the answer was lost.
      if (!left && !updateRequest(mine, now)) return undefined
      return settle(now, mine, left)
    }
    return undefined
  }
  const save = async () => {
    if (!draft || saving) return
    const missing = problemOf(draft, { startsAgent, now: Date.now(), before: before?.draft })
    if (missing) {
      setProblem(missing)
      return
    }
    setSaving(true)
    setProblem(undefined)
    const refused = await asOneTime(
      host,
      draft,
      before ? [before.draft] : tried.current.filter(({ mode }) => mode === 'expression'),
    )
      .then(send)
      .catch(errorMessage)
    setSaving(false)
    onSaved()
    if (refused) setProblem(refused)
    else onClose()
  }

  return (
    <ShadcnDialog
      open
      onOpenChange={(open: boolean, details?: { reason?: string }) => {
        // A stray press beside it is no wish to leave.
        if (!open && details?.reason !== 'outside-press') leave()
      }}
    >
      <ShadcnDialogContent className="cron-edit">
        <ShadcnDialogTitle>{id === undefined ? 'New schedule' : 'Edit schedule'}</ShadcnDialogTitle>
        <ShadcnDialogDescription>
          {startsAgent
            ? draft?.onlyIf
              ? 'The check runs first. If there’s work, the agent starts on the prompt.'
              : 'An agent starts on the prompt at each time, as long as this engine is running.'
            : `Calls ${before?.schedule.functionId ?? 'a function'} at each time.`}
        </ShadcnDialogDescription>
        {draft ? (
          <form
            className="cron-edit-form"
            aria-busy={saving || undefined}
            onSubmit={(event) => {
              event.preventDefault()
              void save()
            }}
          >
            <Fields
              host={host}
              draft={draft}
              change={change}
              startsAgent={startsAgent}
              before={before}
              openChat={conversationId ?? undefined}
              choices={choices}
            />
            {problem ? <StatusPanel role="alert" variant="alert" headline="Not saved" detail={problem} /> : null}
            <ShadcnDialogFooter>
              <Button type="button" variant="ghost" disabled={saving} onClick={leave}>
                Cancel
              </Button>
              <Button type="submit" variant="primary" disabled={saving}>
                {saving ? 'Saving' : 'Save'}
              </Button>
            </ShadcnDialogFooter>
          </form>
        ) : problem ? (
          <StatusPanel
            role="alert"
            variant="alert"
            headline="Could not read this schedule"
            detail={problem}
            action={
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  setProblem(undefined)
                  setAttempt((n) => n + 1)
                }}
              >
                Try again
              </Button>
            }
          />
        ) : (
          <Skeleton className="cron-ui-skeleton" />
        )}
        <ConfirmDialog
          open={discarding}
          onOpenChange={setDiscarding}
          title="Discard what you changed?"
          description="The schedule is not saved."
          confirmLabel="Discard"
          tone="danger"
          onConfirm={onClose}
        />
      </ShadcnDialogContent>
    </ShadcnDialog>
  )
}

function Fields({
  host,
  draft,
  change,
  startsAgent,
  before,
  openChat,
  choices,
}: {
  host: Host
  draft: Draft
  change: (over: Partial<Draft>) => void
  startsAgent: boolean
  before?: Before
  /** The chat on screen, which may be a draft that is not there yet. */
  openChat?: string
  choices: Choices
}) {
  const id = useId()
  const chosen = before?.draft.chat || undefined
  const titles = useChatTitles(host, [openChat, chosen])
  // Its own chat is no chat to choose: that is the first option.
  const own = before && !before.schedule.chatChosen ? before.schedule.chat : undefined
  const chats = [
    ...(chosen ? [{ value: chosen, label: titles[chosen] || 'The chosen chat' }] : []),
    ...(openChat && openChat !== chosen && openChat !== own && openChat in titles
      ? [{ value: openChat, label: titles[openChat] || 'This chat' }]
      : []),
  ]
  // A profile only says how a chat is made. An empty run makes none.
  const made = before && own !== undefined && draft.eachRun !== 'new_chat' && chatToOpen(before.schedule) === own
  const offered = made ? choices.groups.filter((group) => group.label !== PROFILES) : choices.groups
  return (
    <>
      <div className="cron-edit-top">
        <Field label="Name" htmlFor={`${id}-name`} className="cron-edit-grow">
          <Input id={`${id}-name`} value={draft.name} maxLength={120} onChange={(name) => change({ name })} />
        </Field>
        <Field label="Enabled" htmlFor={`${id}-enabled`}>
          <Switch
            id={`${id}-enabled`}
            checked={draft.enabled}
            aria-label="Enabled"
            onChange={(event) => change({ enabled: event.target.checked })}
          />
        </Field>
      </div>
      {startsAgent ? (
        <>
          <Field label="Runs in" htmlFor={`${id}-chat`}>
            <Selector
              id={`${id}-chat`}
              aria-label="Runs in"
              value={draft.chat ? `chat:${draft.chat}` : draft.eachRun}
              onChange={(to) =>
                change(
                  to === 'same_chat' || to === 'new_chat' || to === 'fresh_session'
                    ? { chat: '', eachRun: to }
                    : { chat: to.slice('chat:'.length) },
                )
              }
              options={[
                {
                  value: 'same_chat',
                  label: 'A chat of its own',
                  description: 'Made for the first prompt and used again after that',
                },
                {
                  value: 'new_chat',
                  label: 'A new chat each run',
                  description: 'Each run knows nothing of the ones before',
                },
                {
                  value: 'fresh_session',
                  label: 'Same chat, fresh session',
                  description: 'Each run starts fresh in its chat. Replies continue the latest run.',
                },
                ...chats.map((chat) => ({ ...chat, value: `chat:${chat.value}` })),
              ]}
            />
          </Field>
          {!draft.chat && draft.eachRun === 'fresh_session' ? (
            <span className="cron-saved-line">Each run starts fresh in its chat. Earlier runs stay visible.</span>
          ) : null}
          <Field label="Prompt" htmlFor={`${id}-prompt`}>
            <TextArea
              id={`${id}-prompt`}
              value={draft.prompt}
              onChange={(prompt) => change({ prompt })}
              placeholder="What should the agent do each time this runs?"
            />
          </Field>
          {choices.supportsOnlyIf || before?.draft.onlyIf ? (
            <OnlyIf host={host} value={draft.onlyIf} onChange={(onlyIf) => change({ onlyIf })} />
          ) : null}
          {draft.chat ? null : (
            <Field
              label="Only tell me when it finds something"
              htmlFor={`${id}-quiet`}
              hint="A run that finds nothing is only marked “Nothing to report”. Its chat stays."
            >
              <Switch
                id={`${id}-quiet`}
                checked={draft.quiet}
                aria-label="Only tell me when it finds something"
                onChange={(event) => change({ quiet: event.target.checked })}
              />
            </Field>
          )}
          {draft.chat ? null : draft.harness ? (
            <p className="cron-saved-none">
              Its agent is {draft.harness}
              {draft.runsAs
                ? `, on ${draft.runsAs.slice(draft.runsAs.indexOf(':') + 1)}`
                : ', on its own default model'}
              .
            </p>
          ) : (
            <Field label="Runs as" htmlFor={`${id}-as`} hint={choices.error}>
              <Selector
                id={`${id}-as`}
                aria-label="Runs as"
                value={draft.runsAs || undefined}
                groups={withCurrent(offered, draft.runsAs)}
                loading={choices.loading}
                placeholder={made ? 'Choose a model' : 'Choose a model or a profile'}
                onChange={(runsAs) => change({ runsAs })}
              />
            </Field>
          )}
        </>
      ) : null}
      <Field label="Schedule">
        <SegmentedControl
          aria-label="Schedule type"
          value={draft.mode}
          onChange={(mode) => change(withMode(draft, mode, viewerTimezone(), Date.now(), before?.draft))}
          options={MODES}
        />
      </Field>
      <Times id={id} draft={draft} change={change} />
      {draft.mode === 'interval' ? null : (
        <Field label="Timezone" htmlFor={`${id}-zone`}>
          <Input
            id={`${id}-zone`}
            list={`${id}-zones`}
            value={draft.timezone}
            onChange={(timezone) => change({ timezone })}
          />
          <datalist id={`${id}-zones`}>
            {TIMEZONES.map((zone) => (
              <option key={zone} value={zone} />
            ))}
          </datalist>
        </Field>
      )}
    </>
  )
}

function Times({ id, draft, change }: { id: string; draft: Draft; change: (over: Partial<Draft>) => void }) {
  switch (draft.mode) {
    case 'fixed':
      return (
        <div className="cron-edit-times">
          <Input type="time" aria-label="Run at" value={draft.time} onChange={(time) => change({ time })} />
          <fieldset className="cron-edit-days" aria-label="On these days">
            {DAYS.map((name, day) => {
              const on = draft.days.includes(day)
              const days = on ? draft.days.filter((other) => other !== day) : [...draft.days, day].sort((a, b) => a - b)
              return (
                <button
                  key={name}
                  type="button"
                  className="cron-edit-day"
                  aria-pressed={on}
                  onClick={() => change({ days })}
                >
                  {name}
                </button>
              )
            })}
          </fieldset>
        </div>
      )
    case 'once':
      return (
        <Input
          type="datetime-local"
          aria-label="Run on"
          value={draft.runAt}
          onChange={(runAt) => change({ runAt: runAt.slice(0, 16) })}
        />
      )
    case 'interval':
      return (
        <Selector
          aria-label="Every"
          value={String(draft.minutes)}
          onChange={(minutes) => change({ minutes: Number(minutes) })}
          options={INTERVALS.map((minutes) => ({ value: String(minutes), label: `Every ${intervalLabel(minutes)}` }))}
        />
      )
    case 'expression':
      return (
        <Field label="Cron expression" hint="Second, minute, hour, day, month, weekday" htmlFor={`${id}-expression`}>
          <Input id={`${id}-expression`} value={draft.expression} onChange={(expression) => change({ expression })} />
        </Field>
      )
  }
}
