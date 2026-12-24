/** One version: how it went up, what it served, what it changed and what its log said. */

import {
  type Accessor,
  Button,
  CodeView,
  Column,
  createMemo,
  For,
  Icon,
  iii,
  type JSX,
  Meter,
  Row,
  Show,
  Spinner,
  Text,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { openLog } from '../doors'
import type { Act, Bars, Changes, Deployment, Env, FileInTwo, Line, Stats } from '../model/api'
import {
  type Count,
  clock,
  countOf,
  cutOf,
  lastWords,
  nextSays,
  patchOf,
  type Step,
  servedFor,
  settingName,
  spoken,
  stepsOf,
  type Turn,
  timeOf,
  turnsOf,
  unsaidOf,
  usualOf,
} from '../model/deploys'
import { beforeIt } from '../model/versions'
import { grouped, lasting, many, reasonOf, stageName, stoppedAt, titleOf, why } from '../model/words'
import {
  type Ask,
  activityAsk,
  changesAsk,
  deploymentsAsk,
  FN,
  fileAsk,
  historyAsk,
  type Kept,
  now,
  statsAsk,
  trafficAsk,
  useRead,
  type World,
  weekAsk,
  wordsAsk,
} from '../store'
import { Dated, Figure, Heading, room, Small } from './parts'

// ── What a page of versions reads ───────────────────────────────────────────

/** The versions of one environment, and what is known around them. */
export interface History {
  env: Accessor<Env>
  world: World
  /** Newest first: four weeks of them, the newest ones as they are now. */
  all: Accessor<readonly Deployment[]>
  turns: Accessor<readonly Turn[]>
  kept: Accessor<Kept<readonly Deployment[]>>
  stats: Accessor<Stats | null>
  week: Accessor<Bars | null>
  who: (d: Deployment) => string | null
  /** The people who sent some of these, by name. */
  people: Accessor<readonly string[]>
  /** What came while a version served, by the bars that are all its own; how much of that failed; and why neither is said. */
  served: (t: Turn) => Bars | null
  count: (t: Turn) => Count | null
  unsaid: (t: Turn) => string | null
}

export function useHistory(world: World, env: Accessor<Env>): History {
  const kept = useRead<readonly Deployment[]>(() => deploymentsAsk(env()))
  const older = useRead<readonly Deployment[]>(() => historyAsk(env()))
  const stats = useRead<Stats>(() => statsAsk(env()))
  const week = useRead<Bars>(() => weekAsk(env()))
  const day = useRead<Bars>(() => trafficAsk(env()))
  const activity = useRead<readonly Act[]>(() => activityAsk({ teamId: env().teamId, id: env().projectId }))
  const all = createMemo(() => {
    const byId = new Map((older().value ?? []).map((d) => [d.id, d]))
    for (const d of kept().value ?? []) byId.set(d.id, d)
    return [...byId.values()].sort((a, b) => b.number - a.number)
  })
  const names = createMemo(() => {
    const out = new Map<string, string>()
    for (const a of activity().value ?? []) if (a.person) out.set(a.person, a.who)
    return out
  })
  const who = (d: Deployment) => (d.by ? (names().get(d.by) ?? null) : d.byKey)
  const served = (t: Turn) =>
    t.from === null ? null : (cutOf(day().value, t.from, t.until) ?? cutOf(week().value, t.from, t.until))
  return {
    env,
    world,
    all,
    turns: createMemo(() => turnsOf(all())),
    kept,
    stats: () => stats().value,
    week: () => week().value,
    who,
    people: createMemo(() => [...new Set(all().flatMap((d) => (d.by && names().get(d.by)) || []))].sort()),
    served,
    count: (t) => countOf(served(t), servedFor(t, now())),
    unsaid: (t) =>
      unsaidOf(t, [day().value, week().value]) ??
      (day().error || week().error ? 'Its requests couldn’t be read' : null),
  }
}

/** The page of one version: how it goes, or what stopped it. */
export const openDeploy = (env: Env, id: string): void => void iii.nav.push('deploy', { env: env.id, id })
/** What comes back with an earlier version, and what stays; the newest one it can be when none is named. */
export const openBack = (env: Env, to?: string): void =>
  void iii.nav.push('back', { env: env.id, ...(to ? { to } : {}) })
/** The log of a version, from its first word to its last. */
export const logOf = (env: Env, d: Deployment): (() => void) | null => {
  const open = openLog
  const from = d.startedAt ?? d.createdAt
  return open && (() => open(env, { deployment: d.id, from, to: d.finishedAt ?? now() }))
}

// ── Pieces ──────────────────────────────────────────────────────────────────

const LINE = 12
const STEP_TONE: Record<Step['status'], Tone> = {
  // The ink: `default` is a color of a meter's own.
  passed: 'secondary',
  running: 'muted',
  failed: 'danger',
  canceled: 'dim',
  skipped: 'dim',
  pending: 'dim',
}
/** How a version went up, from its first stage to the last, each as long as it took; what it didn't reach is empty. */
export function Strip(props: { steps: readonly Step[]; label: string; testTag?: string }) {
  const long = (s: Step) => s.took ?? (s.status === 'passed' ? 0 : (s.usual ?? 0))
  const whole = () => Math.max(1, ...[props.steps.reduce((a, s) => a + long(s), 0)])
  return (
    <Row gap={2} testTag={props.testTag} a11yLabel={props.label}>
      <For each={props.steps.filter((s) => s.status !== 'skipped')}>
        {(s) => (
          <Meter
            weight={Math.max(0.03, long(s) / whole())}
            thickness={LINE}
            max={1}
            values={[s.status === 'pending' ? 0 : 1]}
            tones={[STEP_TONE[s.status]]}
          />
        )}
      </For>
    </Row>
  )
}

/** A file and how many of its lines changed. */
export const FileRow = (props: {
  path: string
  added: number | null
  removed: number | null
  onPress?: () => void
  children?: string
}) => (
  <Row gap={8} align="center" testTag={`file:${props.path}`}>
    <Text role="codeSmall" weight={1} maxLines={1} overflow="middle" onPress={props.onPress}>
      {props.path}
    </Text>
    <Text role="codeSmall" tone="success" visible={!!props.added}>{`+${grouped(props.added ?? 0)}`}</Text>
    <Text role="codeSmall" tone="danger" visible={!!props.removed}>{`−${grouped(props.removed ?? 0)}`}</Text>
    <Small visible={!!props.children}>{props.children ?? ''}</Small>
  </Row>
)

/** Two versions side by side, or an agent's own copy beside what it started from; null: this worker can't tell. */
export interface Pair {
  changes: Ask<Changes>
  file: ((path: string) => Ask<FileInTwo>) | null
}
export const pairOf = (world: World, e: Env, from: string, to: string): Pair | null =>
  world.can(FN.changes)
    ? {
        changes: changesAsk(e, from, to),
        file: world.can(FN.file) ? (path) => fileAsk(e, path, from, to) : null,
      }
    : null

/** The files and the settings that are not the same in both, or why that can't be said. */
function ChangeList(props: {
  of: Kept<Changes>
  title: string
  most: number
  onFile?: (path: string) => void
  /** In place of why it can't be compared. */
  otherwise?: () => JSX.Element
}) {
  const files = () => props.of.value?.files ?? []
  const settings = () => props.of.value?.settings ?? []
  const left = () => Math.max(0, files().length - props.most) + Math.max(0, settings().length - props.most)
  const still = () => props.of.value?.still ?? 0
  return (
    <Column gap={6} testTag="changes">
      <Heading
        title={props.title}
        aside={props.of.value ? `${grouped(files().length)} ${files().length === 1 ? 'file' : 'files'}` : undefined}
      />
      <Show
        when={props.of.value}
        fallback={
          <Show when={props.of.error} fallback={<Spinner padding={4} />}>
            {(e) => props.otherwise?.() ?? <Small maxLines={3}>{`Couldn’t compare them: ${why(e())}`}</Small>}
          </Show>
        }
      >
        <For each={files().slice(0, props.most)}>
          {(f) => (
            <FileRow
              path={f.path}
              added={f.added}
              removed={f.removed}
              onPress={props.onFile && !f.secret ? () => props.onFile?.(f.path) : undefined}
            >
              {f.status === 'changed' ? '' : f.status === 'added' ? 'new' : f.status === 'removed' ? 'gone' : 'moved'}
            </FileRow>
          )}
        </For>
        <For each={settings().slice(0, props.most)}>
          {(s) => (
            <Row gap={8} align="center" testTag="setting">
              <Text role="codeSmall" weight={1} maxLines={1} overflow="middle">
                {settingName(s)}
              </Text>
              <Text role="codeSmall" tone="muted" maxLines={1}>
                {s.hidden ? 'changed' : `${s.before ?? 'none'} → ${s.after ?? 'none'}`}
              </Text>
            </Row>
          )}
        </For>
        <Small visible={!files().length && !settings().length && !still()}>The same files and settings</Small>
        <Small visible={left() > 0 || props.of.value?.cut === true}>
          {left() > 0 ? `And ${grouped(left())} more${props.of.value?.cut ? ', at least' : ''}` : 'There may be more'}
        </Small>
        <Small testTag="still" visible={still() > 0}>
          {`It is still at ${many(still(), 'file')}`}
        </Small>
      </Show>
    </Column>
  )
}

/** The same list, with one of its files open under it: on a desk the first one from the start, elsewhere the one that was tapped. */
export function OpenChanges(props: {
  of: Pair | null
  title: string
  most: number
  /** The one that is open. */
  file?: string | null
  /** Without it, none is opened. */
  onFile?: (path: string | null) => void
  otherwise?: () => JSX.Element
}) {
  const changes = useRead<Changes>(() => props.of?.changes ?? null)
  const able = () => !!props.onFile && !!props.of?.file
  const first = () => (room() === 'desk' ? changes().value?.files.find((f) => !f.secret)?.path : null)
  return (
    <Show when={props.of}>
      <ChangeList
        of={changes()}
        title={props.title}
        most={props.most}
        onFile={able() ? (path) => props.onFile?.(props.file === path ? null : path) : undefined}
        otherwise={props.otherwise}
      />
      <Show when={able() ? (props.file ?? first()) : null} keyed>
        {(path: string) => <FileChange path={path} of={() => props.of?.file?.(path) ?? null} />}
      </Show>
    </Show>
  )
}

/** One file, as it was and as it is. */
function FileChange(props: { path: string; of: () => Ask<FileInTwo> | null }) {
  const kept = useRead<FileInTwo>(() => props.of())
  const said = (): string | null => {
    const f = kept().value
    if (!f) return kept().error ? `Couldn’t read it: ${why(kept().error)}` : null
    const w = [f.from.why, f.to.why]
    if (w.includes('secret')) return 'It holds secrets by its name, so it stays closed'
    if (w.includes('binary')) return 'It isn’t text'
    return null
  }
  /** On the side with the most: the same one stands on both. */
  const hidden = () => Math.max(kept().value?.from.hidden ?? 0, kept().value?.to.hidden ?? 0)
  const patch = createMemo(() => {
    const f = kept().value
    return f && !said() ? patchOf(f.from.text ?? '', f.to.text ?? '') : null
  })
  return (
    <Column gap={6} testTag={`patch:${props.path}`}>
      <Text role="codeSmall" tone="muted" maxLines={2}>
        {props.path}
      </Text>
      <Show
        when={patch()}
        fallback={
          <Show when={said()} fallback={<Spinner padding={8} />}>
            <Small>{said() ?? ''}</Small>
          </Show>
        }
      >
        {(p) => (
          <>
            <CodeView text={p().text} language="diff" lineNumbers numbers={p().numbers} />
            <Small visible={p().cut || !!kept().value?.to.cut || !!kept().value?.from.cut}>
              Only the beginning is here
            </Small>
            <Small testTag="hidden" visible={hidden() > 0}>
              {`${many(hidden(), 'value')} hidden`}
            </Small>
            <Small testTag="unhidden" tone="warning" visible={!!kept().value?.unhidden}>
              {kept().value?.unhidden ?? ''}
            </Small>
          </>
        )}
      </Show>
    </Column>
  )
}

/** What a version's log said, or the last of it. */
export function Words(props: {
  env: Env
  deployment: Deployment
  moving: boolean
  most: number
  title: string
  /** The newest first, as it comes. */
  newest?: boolean
}) {
  const kept = useRead<readonly Line[]>(() => wordsAsk(props.env, props.deployment.id, props.moving))
  const rows = createMemo(() => {
    const last = lastWords(kept().value ?? [], props.most)
    return props.newest ? last.reverse() : last
  })
  return (
    <Column gap={6} testTag="words">
      <Row gap={12} align="center">
        <Column weight={1}>
          <Heading title={props.title} aside={props.newest ? 'newest first' : undefined} />
        </Column>
        <Show when={logOf(props.env, props.deployment)}>
          {(open) => (
            <Button testTag="all-log" kind="ghost" small onPress={() => open()()}>
              All of the log
            </Button>
          )}
        </Show>
      </Row>
      <Show
        when={rows().length}
        fallback={
          <Show
            when={kept().value === null && !kept().error}
            fallback={
              <Small testTag="no-words">
                {kept().error
                  ? `Couldn’t read the log: ${why(kept().error)}`
                  : props.moving
                    ? 'It said nothing yet'
                    : 'Its log is gone, or it said nothing: logs are kept for 7 days'}
              </Small>
            }
          >
            <Spinner padding={4} />
          </Show>
        }
      >
        <For each={rows()}>
          {(l) => (
            <Row gap={8} align="start">
              <Timestamp at={l.at} style="time" role="codeSmall" tone="faint" />
              <Text
                role="codeSmall"
                weight={1}
                maxLines={3}
                selectable
                tone={l.level === 'error' ? 'danger' : l.level === 'warn' ? 'warning' : 'default'}
              >
                {spoken(l)}
              </Text>
            </Row>
          )}
        </For>
      </Show>
    </Column>
  )
}

/** `Ana, yesterday` : who sent it and when. */
export function Sent(props: { history: History; d: Deployment }) {
  const who = () => props.history.who(props.d)
  return <Dated words={who() ? `${who()},` : 'Sent'} at={props.d.createdAt} />
}

/** What a failure came to: where it stopped, and what went live after it. */
export const afterFailure = (t: Turn): string => {
  const { d, fixedBy } = t
  const fixed =
    fixedBy?.finishedAt && d.finishedAt
      ? ` #${fixedBy.number} went live ${lasting(fixedBy.finishedAt - d.finishedAt)} later.`
      : ' Nothing went live after it yet.'
  return `It stopped ${stoppedAt(d)}.${fixed}`
}

/** A version in full, beside or under the others. */
export function VersionDetail(props: {
  history: History
  turn: Turn
  /** Its title is over it already. */
  bare?: boolean
  most?: number
}) {
  const h = () => props.history
  const t = () => props.turn
  const d = () => t().d
  const steps = createMemo(() => stepsOf(d(), h().all()))
  const usual = () => usualOf(h().all(), d())
  const before = createMemo(() => beforeIt(h().all(), d()))
  const longest = () => [...steps()].sort((a, b) => (b.took ?? 0) - (a.took ?? 0))[0]
  const counted = createMemo(() => h().count(t()))
  const served = () => servedFor(t(), now())
  return (
    <Column gap={18} testTag={`version:${d().number}`}>
      <Show when={!props.bare}>
        <Column gap={4}>
          <Row gap={8} align="center">
            <Text role="large" weight={1} maxLines={3}>
              {titleOf(d(), h().all())}
            </Text>
            <Text role="codeSmall" tone="muted">
              {d().sha?.slice(0, 7) ?? ''}
            </Text>
          </Row>
          <Sent history={h()} d={d()} />
        </Column>
      </Show>
      <Show when={t().went === 'failed'}>
        <Text tone="secondary" maxLines={5} testTag="failure">
          {[reasonOf(d()), afterFailure(t())].filter((x) => x).join(' ')}
        </Text>
      </Show>
      <Show when={t().went === 'never'}>
        <Show
          when={t().next}
          fallback={
            <Text tone="secondary" maxLines={3} testTag="never-live">
              {neverSays(t())}
            </Text>
          }
        >
          {(next) => (
            <Row gap={8} align="center" testTag="never-live">
              <Text
                role="strong"
                maxLines={3}
                padding={[12, 0]}
                testTag="see-next"
                onPress={() => openDeploy(h().env(), next().d.id)}
              >
                {nextSays(d(), next())}
              </Text>
              <Icon name="chevron-right" size={16} tone="muted" />
            </Row>
          )}
        </Show>
      </Show>
      <Row gap={16} align="start">
        <Show when={t().took}>
          {(ms) => (
            <Figure
              testTag="v-took"
              value={clock(ms())}
              label={
                t().went === 'failed' ? 'until it failed' : t().went === 'never' ? 'until it stopped' : 'to go live'
              }
            />
          )}
        </Show>
        <Show when={served()}>
          {(ms) => (
            <Figure testTag="v-served" value={lasting(ms())} label={d().current ? 'serving so far' : 'served'} />
          )}
        </Show>
        <Show when={counted()}>
          {(c) => (
            <Figure
              testTag="v-failed"
              value={grouped(c().errors)}
              tone={c().errors && c().errors / Math.max(1, c().requests) >= 0.01 ? 'danger' : undefined}
              label={`failed of ${grouped(c().requests)}${timeOf(c(), served())}`}
            />
          )}
        </Show>
      </Row>
      <Show when={steps().length > 0 && steps().some((s) => s.took !== null)}>
        <Column gap={6}>
          <Heading title="ON ITS WAY UP" aside={usual() ? `usually ${clock(usual() as number)}` : undefined} />
          <Strip
            testTag="strip"
            steps={steps()}
            label={steps()
              .map((s) => `${s.title}, ${s.status}`)
              .join('. ')}
          />
          <Row gap={8} align="center">
            <Small weight={1} maxLines={2}>
              {longest()?.took ? `${longest().title} took ${clock(longest().took as number)} of it` : ''}
            </Small>
            <Button
              testTag="see-how"
              kind="ghost"
              small
              trailingIcon="chevron-right"
              visible={!props.bare && (t().went === 'live' || t().went === 'past')}
              onPress={() => openDeploy(h().env(), d().id)}
            >
              {`How #${d().number} went up`}
            </Button>
          </Row>
        </Column>
      </Show>
      <Show when={before()}>
        {(b) => (
          <OpenChanges
            of={pairOf(h().world, h().env(), b().id, d().id)}
            title={`CHANGED SINCE #${b().number}`}
            most={props.most ?? 5}
          />
        )}
      </Show>
    </Column>
  )
}

/** Why a version never went live, when it didn't fail and nothing here took its place. */
const neverSays = (t: Turn): string => {
  if (t.d.status === 'replaced') return 'A newer version took its place before it went live.'
  const at = t.d.stages.find((s) => s.status === 'canceled')
  return `It was canceled${at ? ` at ${stageName(at.name)}` : ''}. Nothing changed for its visitors.`
}
