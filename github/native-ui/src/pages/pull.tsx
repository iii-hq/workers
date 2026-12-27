/** A pull request (G14): what it does, what it shows, its checks, its files and what was said, and the answers it takes. */

import {
  type Accessor,
  Badge,
  Button,
  Card,
  Checkbox,
  Chip,
  CodeView,
  Column,
  createMemo,
  createSignal,
  EmptyState,
  For,
  Icon,
  iii,
  type JSX,
  ListRow,
  Match,
  Row,
  Scroll,
  Segmented,
  Sheet,
  Show,
  Spinner,
  StatusPanel,
  type StatusVariant,
  Steps,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import {
  approve,
  approveAsking,
  askForChanges,
  backToDraft,
  copy,
  dismissMine,
  giveCheckToAgent,
  giveConflictsToAgent,
  giveToAgent,
  type MenuItem,
  merge,
  open,
  revert,
  runAgain,
  stopAuto,
  type Went,
  whole,
} from '../actions'
import { Body, openPicture } from '../body'
import type { ArtifactCard, Artifacts, ChangedFile, Check, Files, Item, Pull, PullFacts, Ref, Tie } from '../model/api'
import { urlOf } from '../model/api'
import { ROW } from '../model/much'
import {
  brokenRuns,
  byOutcome,
  checkName,
  count,
  fileName,
  flows,
  folderOf,
  kindIcon,
  mergeStep,
  nameOf,
  noChecks,
  opinionText,
  pipelineSaid,
  type Standing,
  standing,
  stepState,
  took,
  wayName,
  waySay,
} from '../model/say'
import { Moved, type Seen, useShown } from '../seen'
import { FilmTile, Tile } from '../shots'
import {
  artifactsSlot,
  filesSlot,
  logSlot,
  type Reading,
  rerunOf,
  rerunsOf,
  useFirst,
  useSlot,
  useWords,
} from '../store'
import { Act, isWide, Keyed, Read, Section, Some, under, useHere } from '../ui'
import { ReadyIt } from './ready'
import { againState, runAgainText } from './repos'
import { Answer, CardHead, Size, spoken, Talk } from './shared'

export type Tab = 'about' | 'artifacts' | 'checks' | 'files' | 'talk'

const LOOK: Record<Standing, { variant: StatusVariant; icon: string }> = {
  bad: { variant: 'alert', icon: 'circle-alert' },
  running: { variant: 'info', icon: 'hourglass' },
  ok: { variant: 'success', icon: 'circle-check' },
  waits: { variant: 'info', icon: 'clock' },
  draft: { variant: 'info', icon: 'pen-line' },
  in: { variant: 'info', icon: 'git-merge' },
  closed: { variant: 'info', icon: 'circle-x' },
}

const facts = (i: Item) => i.card.pr as PullFacts
const pullOf = (i: Item) => i.pull as Pull

/** Its title, who and when, how much, and one sentence for how it stands. */
export function PullHead(props: { item: Item; reading: Reading<Item> }) {
  return (
    <Column gap={14}>
      <CardHead card={props.item.card} />
      <Stands item={props.item} reading={props.reading} />
    </Column>
  )
}

/** How it stands, in a sentence; a check asked to run again counts from here on. */
export function Stands(props: { item: Item; reading: Reading<Item> }) {
  const card = () => props.item.card
  const now = createMemo(() => {
    const a = rerunOf(card())
    if (a && againState(a, props.reading) === 'running') {
      const said = opinionText(card(), props.item.viewer)
      const after = pullOf(props.item).autoMethod ? ' It goes in when it passes.' : ''
      return { state: 'running' as const, text: `${said ? `${said} ` : ''}${runAgainText(a)}.${after}`, since: a.at }
    }
    return { ...standing(card(), pullOf(props.item), props.item.viewer, props.item.milestone), since: null }
  })
  return (
    <StatusPanel
      testTag="standing"
      variant={LOOK[now().state].variant}
      icon={LOOK[now().state].icon}
      headline={now().text}
      action={
        <Show when={now().since} fallback={<Spinner size={16} visible={now().state === 'running'} />}>
          <Timestamp at={now().since} style="elapsed" role="codeSmall" tone="muted" />
        </Show>
      }
    />
  )
}

/** The parts, one at a time. */
export function PullTabs(props: { item: Item; tab: Tab; pick: (t: Tab) => void; artifacts: Artifacts | null }) {
  const tabs = (): [Tab, string, number | null][] => [
    ['about', 'Description', null],
    ['artifacts', 'Artifacts', props.artifacts?.available ? props.artifacts.artifacts.length : null],
    ['checks', 'Checks', facts(props.item).checks.total],
    ['files', 'Files', facts(props.item).files],
    ['talk', 'Conversation', spoken(props.item)],
  ]
  return (
    <Scroll axis="horizontal" gap={8} testTag="tabs" snap="start" at={tabs().findIndex(([id]) => id === props.tab)}>
      <For each={tabs()}>
        {([id, name, n]) => (
          <Chip testTag={`tab-${id}`} selected={props.tab === id} onPress={() => props.pick(id)}>
            {n ? `${name} ${n}` : name}
          </Chip>
        )}
      </For>
    </Scroll>
  )
}

export function PullView(props: { item: Item; reading: Reading<Item>; first?: Tab }) {
  const [tab, setTab] = createSignal<Tab>(props.first ?? 'about')
  const at = (): Ref => props.item.card
  const artifacts = useSlot(() => artifactsSlot(at()))
  useFirst(at, artifacts.value)
  return (
    <Scroll weight={1} testTag="pull">
      <Column gap={18} padding={16}>
        <PullHead item={props.item} reading={props.reading} />
        <PullTabs item={props.item} tab={tab()} pick={setTab} artifacts={artifacts.value()} />
        <Choose>
          <Match when={tab() === 'about'}>
            <Pipeline item={props.item} go={() => setTab('checks')} />
            <About item={props.item} artifacts={artifacts} />
          </Match>
          <Match when={tab() === 'artifacts'}>
            <ArtifactList at={at()} of={artifacts} />
          </Match>
          <Match when={tab() === 'checks'}>
            <Checks item={props.item} />
          </Match>
          <Match when={tab() === 'files'}>
            <FileList at={at()} item={props.reading} />
          </Match>
          <Match when={tab() === 'talk'}>
            <Column gap={18}>
              <Talk item={props.item} at={at()} />
              <Answer item={props.item} />
            </Column>
          </Match>
        </Choose>
      </Column>
    </Scroll>
  )
}

// ── What it does ────────────────────────────────────────────────────────────

export function About(props: { item: Item; artifacts: Reading<Artifacts>; bare?: boolean }) {
  const at = (): Ref => props.item.card
  return (
    <Column gap={20}>
      <Body
        text={props.item.body}
        at={at()}
        on={props.item.card.url}
        cut={props.item.cut}
        empty="It has no description."
      />
      <Show when={!props.bare}>
        <Strip at={at()} of={props.artifacts.value()} />
        <Ties item={props.item} />
      </Show>
    </Column>
  )
}

export const what = (a: ArtifactCard): string => {
  if (a.kind === 'html') return 'A report you can play with'
  const parts = [a.pictures ? count(a.pictures, 'picture') : '', a.videos ? count(a.videos, 'video') : ''].filter(
    Boolean,
  )
  return parts.join(', ') || 'Text'
}

/** What its artifacts carry, one touch from the description: the pictures, and with `all` the other reports too. */
export function Strip(props: { at: Ref; of: Artifacts | null; all?: boolean }) {
  const from = () => props.of?.artifacts.find((a) => a.media.length)
  const rest = () => (props.all ? (props.of?.artifacts ?? []).filter((a) => a !== from()) : [])
  const made = () => {
    const a = from() ?? rest()[0]
    if (!a) return ''
    const late = freshness(a.behind)
    return `by ${nameOf(a.by)}, ${late.late ? late.text : 'for the newest commit'}`
  }
  return (
    <Show when={from() || rest().length}>
      <Section
        title={props.all ? 'Artifacts' : 'What it looks like'}
        aside={props.all ? made() : what(from() as ArtifactCard)}
        testTag="strip"
      >
        <Scroll axis="horizontal" gap={10} snap="start">
          <Show when={from()}>{(a: Accessor<ArtifactCard>) => <Thumbs at={props.at} artifact={a()} most={8} />}</Show>
          <For each={rest()}>
            {(a) => (
              <Card
                testTag={`made-${a.number}`}
                width={176}
                height={THUMB}
                padding={14}
                onPress={() => openArtifact(props.at, a.number)}
              >
                <Column height={THUMB - 30} gap={6}>
                  <Icon name={a.kind === 'html' ? 'sliders-horizontal' : 'file'} tone="muted" />
                  <Column weight={1} />
                  <Text role="strong" maxLines={2}>
                    {a.name}
                  </Text>
                  <Text role="small" tone="muted" maxLines={1}>
                    {freshness(a.behind).late ? freshness(a.behind).text : a.kind === 'html' ? 'A report' : what(a)}
                  </Text>
                </Column>
              </Card>
            )}
          </For>
        </Scroll>
      </Section>
    </Show>
  )
}

export const openArtifact = (at: Ref, artifact: number, url?: string): void =>
  void iii.nav.push('artifact', { repo: at.repo, number: at.number, artifact, ...(url ? { url } : {}) })

const THUMB = 176

function Thumbs(props: { at: Ref; artifact: ArtifactCard; most: number }) {
  // On a wide page the gallery has it, with what it was before beside it.
  const show = (url: string) =>
    isWide()
      ? openArtifact(props.at, props.artifact.number, url)
      : openPicture({ ...props.at, artifact: props.artifact.number }, url)
  return (
    <For each={props.artifact.media.slice(0, props.most)}>
      {(m) => (
        <Show when={m.kind === 'picture'} fallback={<FilmTile height={THUMB} onPress={() => show(m.url)} />}>
          <Tile at={props.at} url={m.url} alt={m.alt} height={THUMB} onPress={() => show(m.url)} />
        </Show>
      )}
    </For>
  )
}

/** What it closes, or what closes it. */
export function Ties(props: { item: Item }) {
  const state = (t: Tie) =>
    t.state === 'MERGED'
      ? 'Merged'
      : t.state === 'CLOSED'
        ? 'Closed'
        : t.kind === 'issue'
          ? 'Closes when this goes in'
          : 'Open'
  return (
    <Show when={props.item.ties.length}>
      <Section title="Tied to" testTag="ties">
        <Column>
          <For each={props.item.ties}>
            {(t) => (
              <ListRow
                testTag={`tie-${t.number}`}
                title={t.title}
                subtitle={`#${t.number} · ${state(t)}`}
                icon={kindIcon(t.kind)}
                chevron
                onPress={() => open(t)}
              />
            )}
          </For>
        </Column>
      </Section>
    </Show>
  )
}

// ── What it shows ───────────────────────────────────────────────────────────

/** For which commit it was made, against the newest. */
export const freshness = (behind: number | null): { text: string; late: boolean } =>
  behind === 0
    ? { text: 'For the newest commit', late: false }
    : behind === null
      ? { text: 'For a commit that is no longer here', late: true }
      : { text: `${count(behind, 'commit')} behind`, late: true }

export function ArtifactList(props: { at: Ref; of: Reading<Artifacts> }) {
  return (
    <Read of={props.of} on={urlOf(props.at)}>
      {(a: Accessor<Artifacts>) => (
        <Show
          when={a().available}
          fallback={
            <EmptyState
              testTag="no-artifacts-here"
              icon="image"
              title="GitHub doesn’t serve artifacts here"
              description={a().why ?? 'They are a preview, and it is not on for this repository or this account.'}
            />
          }
        >
          <Show
            when={a().artifacts.length}
            fallback={
              <EmptyState
                testTag="no-artifacts"
                icon="image"
                title="No artifacts yet"
                description="Pictures, a recording or a report of what was built, left here by whoever built it."
              />
            }
          >
            <Column gap={12} testTag="artifacts">
              <Some each={a().artifacts} by={(one) => String(one.number)} weigh={() => 5 * ROW}>
                {(one) => <ArtifactBox at={props.at} artifact={one()} />}
              </Some>
            </Column>
          </Show>
        </Show>
      )}
    </Read>
  )
}

function ArtifactBox(props: { at: Ref; artifact: ArtifactCard }) {
  const a = () => props.artifact
  const open = () => openArtifact(props.at, a().number)
  return (
    <Card testTag={`artifact-${a().number}`} gap={12} onPress={open}>
      <Show when={a().media.length}>
        <Scroll axis="horizontal" gap={10} snap="start">
          <Thumbs at={props.at} artifact={a()} most={4} />
        </Scroll>
      </Show>
      <Column gap={2}>
        <Text role="strong" maxLines={2}>
          {a().name}
        </Text>
        <Text role="small" tone="muted" maxLines={1}>
          {`${what(a())} · by ${nameOf(a().by)}`}
        </Text>
      </Column>
      <Text role="small" tone="muted" maxLines={2} visible={!a().media.length && !!a().excerpt}>
        {a().excerpt}
      </Text>
      <Row gap={8} align="center">
        <Badge text={freshness(a().behind).text} variant={freshness(a().behind).late ? 'warn' : 'ok'} />
        <Timestamp at={a().updated} style="relative" role="small" tone="muted" />
      </Row>
    </Card>
  )
}

// ── Its checks ──────────────────────────────────────────────────────────────

/** Its checks at a glance, a line for each workflow; with none, why. */
export function Pipeline(props: { item: Item; go: () => void }) {
  const checks = () => facts(props.item).checks
  return (
    <Show when={checks().total || props.item.card.state === 'OPEN'}>
      <Section
        title="Pipeline"
        aside={checks().total ? pipelineSaid(checks()) : `newest commit, ${facts(props.item).head.slice(0, 7)}`}
        testTag="pipeline"
      >
        <Show when={pullOf(props.item).checks.length} fallback={<NoChecks item={props.item} />}>
          <Flows checks={pullOf(props.item).checks} at={props.item.readAt} onPress={props.go} />
        </Show>
      </Section>
    </Show>
  )
}

function Flows(props: { checks: Check[]; at: number | null; onPress?: () => void }) {
  return <Steps items={flows(props.checks, props.at)} onSelect={() => props.onPress?.()} />
}

/** The newest commit has none: why, as far as that is known, and how the last one before it went. */
function NoChecks(props: { item: Item }) {
  const why = createMemo(() => noChecks(props.item))
  return (
    <Column gap={12} testTag="no-checks">
      <Column gap={2}>
        <Text role="strong">{why().title}</Text>
        <Text tone="muted">{why().detail}</Text>
      </Column>
      <Show when={why().conflicts}>
        <Row>
          <Act
            testTag="conflicts-to-agent"
            kind="outline"
            small
            icon="bot"
            onPress={() => void giveConflictsToAgent(props.item)}
          >
            Give the conflicts to an agent
          </Act>
        </Row>
      </Show>
      <Show when={pullOf(props.item).lastRun}>
        {(last: Accessor<NonNullable<Pull['lastRun']>>) => (
          <Column gap={8} testTag="last-run">
            <Row gap={12}>
              <Text role="small" tone="muted" weight={1}>
                {`Last one that ran, ${count(last().behind, 'commit')} before`}
              </Text>
              <Timestamp at={last().at} style="relative" role="small" tone="muted" />
            </Row>
            <Flows checks={last().checks} at={last().at} />
          </Column>
        )}
      </Show>
    </Column>
  )
}

export function Checks(props: { item: Item }) {
  const all = createMemo(() => byOutcome(pullOf(props.item).checks))
  const bad = createMemo(() =>
    all()
      .filter((c) => c.outcome === 'failed' || c.outcome === 'cancelled')
      .slice(0, 5),
  )
  // Each once: the cards have what failed, with what to do about it.
  const checks = createMemo(() => all().filter((c) => !bad().includes(c)))
  const steps = () =>
    checks().map((c) => ({
      title: checkName(c.name),
      detail: c.outcome === 'running' ? 'Running' : undefined,
      end: c.outcome === 'running' ? undefined : took(c.started, c.completed) || undefined,
      state: stepState(c.outcome),
    }))
  return (
    <Show when={all().length} fallback={<NoChecks item={props.item} />}>
      <Column gap={16} testTag="checks">
        <Keyed each={bad()} by={(c) => `${c.run} ${c.name}`}>
          {(c) => <Failed item={props.item} check={c()} />}
        </Keyed>
        <Steps
          items={steps()}
          onSelect={(i) => {
            const link = checks()[i]?.link
            if (link) void iii.openUrl(link)
          }}
        />
      </Column>
    </Show>
  )
}

/** A check that failed: why, in its own words, and what to do about it (`brief`: elsewhere). */
export function Failed(props: { item: Item; check: Check; brief?: boolean; children?: JSX.Element }) {
  const [shown, setShown] = createSignal(false)
  const at = (): Ref => props.item.card
  const log = useSlot(() => (props.check.run ? logSlot(at().repo, props.check.run) : null))
  const steps = createMemo(() => {
    const all = log.value() ?? []
    const own = all.filter((s) => props.check.name.includes(s.job) || s.job.includes(props.check.name))
    return own.length ? own : all
  })
  const error = () => steps().find((s) => s.errors.length)?.errors[0]
  const lines = () => steps().flatMap((s) => s.lines)
  const marked = () => {
    const errors = new Set(steps().flatMap((s) => s.errors))
    return lines().flatMap((l, i) => (errors.has(l.trim()) || l.startsWith('>') ? [i + 1] : []))
  }
  const cancelled = () => props.check.outcome === 'cancelled'
  const again = () => rerunsOf(at()).some((a) => a.run === props.check.run)
  return (
    <Card testTag={`failed-${props.check.name}`} tone={cancelled() ? 'warning' : 'danger'} gap={10}>
      <Row gap={10} align="center">
        <Icon name="circle-x" size={18} tone={cancelled() ? 'warning' : 'danger'} />
        <Text role="strong" weight={1} maxLines={2}>
          {`${checkName(props.check.name)} ${cancelled() ? 'was cancelled' : 'failed'}`}
        </Text>
        <Text role="codeSmall" tone="muted">
          {took(props.check.started, props.check.completed)}
        </Text>
      </Row>
      <Show when={error()}>{(e: Accessor<string>) => <Text selectable>{e()}</Text>}</Show>
      <Show when={props.check.run && !log.value() && !log.error()}>
        <Text role="small" tone="muted">
          Reading what it printed…
        </Text>
      </Show>
      <Show when={log.error()}>
        {(e) => (
          <Text role="small" tone="muted">
            {`Its log could not be read: ${e().message}`}
          </Text>
        )}
      </Show>
      {props.children}
      <Row gap={8} wrap visible={!props.brief}>
        <Act
          testTag="run-again"
          about={String(props.check.run)}
          kind="outline"
          small
          icon="rotate-ccw"
          visible={!!props.check.run && props.item.can.write}
          loading={again()}
          onPress={() => void runAgain(at(), props.check.run as number, props.check.name)}
        >
          Run again
        </Act>
        <Button testTag="log" kind="outline" small visible={lines().length > 0} onPress={() => setShown(!shown())}>
          {shown() ? 'Hide the log' : 'See the log'}
        </Button>
        <Act
          testTag="to-agent"
          kind="outline"
          small
          icon="bot"
          onPress={() => void giveCheckToAgent(props.item.card, props.check, lines().slice(-60).join('\n'))}
        >
          Give it to an agent
        </Act>
        <Button
          kind="ghost"
          small
          visible={!props.check.run && !!props.check.link}
          onPress={() => void iii.openUrl(props.check.link as string)}
        >
          Open where it ran
        </Button>
      </Row>
      <Show when={shown()}>
        <CodeView testTag="log-text" text={lines().join('\n')} highlight={marked()} />
      </Show>
    </Card>
  )
}

// ── Its files ───────────────────────────────────────────────────────────────

const STATUS: Record<string, string> = { added: 'New', removed: 'Removed', renamed: 'Renamed', copied: 'Copied' }
export const fileLine = (f: ChangedFile): string =>
  [
    STATUS[f.status],
    f.was && f.was !== f.path ? `was ${f.was}` : folderOf(f.path) || 'At the top',
    f.openThreads ? count(f.openThreads, 'open thread') : '',
    f.changedSince ? 'changed since you read it' : '',
  ]
    .filter(Boolean)
    .join(' · ')

export function FileList(props: { at: Ref; item: Reading<Item> }) {
  const files = useSlot(() => filesSlot(props.at))
  useShown(files, 'files')
  const go = (f: ChangedFile) =>
    void iii.nav.push('file', { repo: props.at.repo, number: props.at.number, path: f.path })
  return (
    <Read of={files} on={urlOf(props.at)}>
      {(v: Accessor<Files>) => (
        <Column testTag="files">
          <Show when={v().files.some((f) => f.viewed)}>
            <Text role="small" tone="muted" padding={[0, 0, 8, 0]}>
              {`${v().files.filter((f) => f.viewed).length} of ${v().total} read`}
            </Text>
          </Show>
          <Some each={v().files} by={(f) => f.path} weigh={() => ROW}>
            {(f) => (
              <ListRow
                testTag={`file-${f().path}`}
                title={fileName(f().path)}
                subtitle={fileLine(f())}
                padding={[4, 0]}
                leading={
                  <Icon name={f().viewed ? 'check' : 'file'} size={16} tone={f().viewed ? 'success' : 'muted'} />
                }
                trailing={<Size additions={f().additions} deletions={f().deletions} />}
                onPress={() => go(f())}
              />
            )}
          </Some>
          <Text role="small" tone="muted" visible={v().total > v().files.length} padding={[8, 0]}>
            {`${count(v().total - v().files.length, 'more file')} on GitHub`}
          </Text>
        </Column>
      )}
    </Read>
  )
}

// ── The answers it takes ────────────────────────────────────────────────────

/** What a key of a wide page does with the answers. */
export interface Answers {
  yes: () => void
  merge: () => void
}

/** What the list beside a pull request takes of a wide page. */
const LIST = 361

/** The three answers, and what stands in their way: in a row under a page, or in a column of a wide one. */
export function PullFooter(props: { item: Item; seen: Seen; stacked?: boolean; bind?: (keys: Answers) => void }) {
  const [sheet, setSheet] = createSignal<Asks>('')
  const [busy, setBusy] = createSignal(false)
  const card = () => props.item.card
  const mine = () => pullOf(props.item).myReview
  const said = () => !!mine()?.approved && !mine()?.older
  const yes = async (go: typeof approve = approve) => {
    if (busy()) return
    setBusy(true)
    const review = mine()
    if (said() && review) await dismissMine(card(), review.id, true)
    else await go(card(), props.seen.sha())
    setBusy(false)
  }
  const isOpen = () => card().state === 'OPEN'
  const auto = () => !!pullOf(props.item).autoMethod
  const reviews = () => isOpen() && props.item.can.review
  const draft = () => isOpen() && facts(props.item).draft
  const merges = () => isOpen() && props.item.can.merge && !draft() && !auto() && !pullOf(props.item).inQueue
  const readies = () => draft() && props.item.can.ready
  const still = () => props.seen.ready()
  props.bind?.({
    yes: () => {
      if (reviews() && !said() && still()) void yes(approveAsking)
    },
    merge: () => {
      if (merges() && still()) setSheet('merge')
    },
  })
  // Three answers in a narrow row need all of it.
  const hint = (key: string) => (props.bind && (props.stacked || !under(840)) ? key : undefined)
  const stops = () => isOpen() && props.item.can.merge && auto()
  // What the answers take beside each other, their words whole; with less, two rows.
  const rows = () => {
    const needs = !reviews() ? 0 : merges() ? 392 : stops() ? 492 : 0
    return !!props.stacked || under(needs + (props.bind ? LIST : 0))
  }
  const Ask = (p: { weight: number }) => (
    <Button
      testTag="ask"
      kind="outline"
      weight={p.weight}
      visible={reviews()}
      enabled={still()}
      onPress={() => setSheet('ask')}
    >
      Ask for changes
    </Button>
  )
  const Yes = (p: { weight?: number }) => (
    <Act
      testTag="approve"
      about={props.seen.about()}
      kind="outline"
      keys={said() ? undefined : hint('a')}
      weight={p.weight ?? 0}
      visible={reviews()}
      icon={said() ? 'check' : undefined}
      enabled={said() || still()}
      loading={busy()}
      onPress={() => void yes()}
    >
      {said() ? 'Approved' : 'Approve'}
    </Act>
  )
  const In = (p: { weight?: number; width?: number }) => (
    <>
      <Act
        testTag="merge"
        about={props.seen.about()}
        kind="primary"
        keys={hint('m')}
        weight={p.weight ?? 0}
        width={p.width}
        visible={merges()}
        enabled={still()}
        onPress={() => setSheet('merge')}
      >
        {verb()}
      </Act>
      <Act
        testTag="ready"
        about={props.seen.about()}
        kind="primary"
        weight={p.weight ?? 0}
        width={p.width}
        visible={readies()}
        enabled={still()}
        onPress={() => setSheet('ready')}
      >
        Ready for review
      </Act>
      <Act
        testTag="stop-auto"
        kind="outline"
        weight={p.weight ?? 0}
        width={p.width}
        visible={stops()}
        onPress={() => void stopAuto(card())}
      >
        Don’t merge by itself
      </Act>
      <Act
        testTag="revert"
        kind="outline"
        weight={p.weight ?? 0}
        width={p.width}
        visible={card().state === 'MERGED' && props.item.can.write}
        onPress={() => void revert(props.item)}
      >
        Take it back out
      </Act>
    </>
  )
  // Where there is room for it; either way the sheet asks first.
  const verb = () => {
    const { step } = mergeStep(card(), pullOf(props.item), props.item.can)
    if (!rows()) return 'Merge'
    return step === 'rerun' ? 'Run again, then merge' : step === 'auto' ? 'Merge when it passes' : 'Merge'
  }
  const Since = () => (
    <Show when={(reviews() || merges() || readies()) && !still()}>
      <Column padding={props.stacked ? [0, 0, 12, 0] : [12, 16, 0, 16]}>
        <Moved seen={props.seen} />
      </Column>
    </Show>
  )
  return (
    <Column>
      <Since />
      <Show
        when={rows()}
        fallback={
          <Row gap={8} padding={[12, 16]} testTag="answers">
            <Ask weight={merges() ? 1.9 : 0.8} />
            <Yes />
            <In weight={1} />
            <Act
              testTag="whats-next"
              kind="primary"
              weight={1}
              visible={!isOpen()}
              onPress={() => void iii.nav.push('next')}
            >
              What is next
            </Act>
          </Row>
        }
      >
        <Column gap={8} padding={props.stacked ? 0 : [12, 16]} testTag="answers">
          <In width={-1} />
          <Row gap={8} visible={reviews()}>
            <Yes weight={1} />
            <Ask weight={1.25} />
          </Row>
        </Column>
      </Show>
      <Asking what={sheet()} item={props.item} seen={props.seen} onDone={() => setSheet('')} />
    </Column>
  )
}

export type Asks = '' | 'ask' | 'merge' | 'ready'
const SHEETS = ['ask', 'merge', 'ready'] as const
/** The sheets of the answers, one at a time. A merge and a way out of draft need all of it. */
export function Asking(props: {
  what: Asks
  item: Item | { card: Item['card'] }
  seen: Seen
  onDone: () => void
  /** What became of it, in a few words. */
  onSent?: (what: string, icon?: string) => void
}) {
  const all = () => ('pull' in props.item && props.item.pull ? (props.item as Item) : null)
  const title = () => {
    const i = all()
    if (props.what === 'ask' || !i) return 'What should change?'
    return props.what === 'merge'
      ? `Merge ${whole(i.card)} into ${pullOf(i).base}`
      : `Who should look at #${i.card.number}?`
  }
  return (
    <For each={SHEETS}>
      {(one) => (
        <Sheet
          testTag={`${one}-sheet`}
          open={props.what === one}
          title={props.what === one ? title() : undefined}
          onDismiss={props.onDone}
        >
          <Show when={props.what === one && (one === 'ask' || all())}>
            <Choose>
              <Match when={one === 'ask'}>
                <AskFor
                  item={props.item}
                  seen={props.seen}
                  onDone={props.onDone}
                  onSent={() => props.onSent?.('You asked for changes')}
                />
              </Match>
              <Match when={one === 'merge'}>
                <MergeIt
                  item={all() as Item}
                  seen={props.seen}
                  onDone={props.onDone}
                  onSent={(went) => props.onSent?.(wentText(went, all()?.pull?.base ?? 'the branch'), 'git-merge')}
                />
              </Match>
              <Match when={one === 'ready'}>
                <ReadyIt
                  item={all() as Item}
                  seen={props.seen}
                  onDone={props.onDone}
                  onSent={(what) => props.onSent?.(what, 'git-pull-request')}
                />
              </Match>
            </Choose>
          </Show>
        </Sheet>
      )}
    </For>
  )
}

const wentText = (went: Went, base: string): string =>
  went === 'in'
    ? `Merged into ${base}`
    : went === 'queue'
      ? `In the queue of ${base}`
      : went === 'later'
        ? 'Goes in when it passes'
        : 'Asked GitHub to merge it'

/** `onSent` hears that it went, `onDone` that the sheet is to go. */
function AskFor(props: { item: Item | { card: Item['card'] }; seen: Seen; onDone: () => void; onSent?: () => void }) {
  const card = () => props.item.card
  const [typed, setTyped, send, going] = useWords(card().repo, `ask ${whole(card())}`)
  const here = useHere()
  const go = async () => {
    if (!(await send((text) => askForChanges(card(), props.seen.sha(), text)))) return
    if (here()) props.onDone()
    props.onSent?.()
  }
  return (
    <Column gap={14} padding={[0, 0, 16, 0]}>
      <TextField
        testTag="ask-text"
        placeholder={
          card().author.bot
            ? `${nameOf(card().author)} reads this and pushes again`
            : `${nameOf(card().author)} reads this`
        }
        lines={5}
        autofocus
        value={typed()}
        onChange={setTyped}
      />
      <Moved seen={props.seen} />
      <Row gap={10}>
        <Button weight={1} kind="outline" onPress={props.onDone}>
          Cancel
        </Button>
        <Act
          testTag="ask-send"
          about={props.seen.about()}
          weight={1}
          kind="primary"
          enabled={!!typed().trim() && props.seen.ready()}
          loading={going()}
          onPress={() => void go()}
        >
          Ask for it
        </Act>
      </Row>
    </Column>
  )
}

function MergeIt(props: { item: Item; seen: Seen; onDone: () => void; onSent?: (went: Went) => void }) {
  const card = () => props.item.card
  const pull = () => pullOf(props.item)
  const now = () => mergeStep(card(), pull(), props.item.can)
  const ways = () => pull().methods
  const [way, setWay] = createSignal(0)
  const method = () => ways()[way()] ?? 'merge'
  const own = () => !pull().deletesBranch && !pull().fork
  const [drop, setDrop] = createSignal(true)
  const [busy, setBusy] = createSignal(false)
  const here = useHere()
  // Only when all of them are here to count.
  const commits = () => (props.item.earlier ? 0 : props.item.talk.reduce((n, e) => n + e.commits.length, 0))
  const closes = () => {
    const ties = facts(props.item).closes
    if (!ties.length) return ''
    const names = ties.slice(0, 3).map((t) => `#${t.number}`)
    return `It closes ${names.join(' and ')}.`
  }
  const text = () => {
    const base = pull().base
    switch (now().step) {
      case 'rerun':
        return `${now().why} Run again what failed, and it goes into ${base} by itself when everything passes.`
      case 'auto':
        return `${now().why} Say yes now, and it goes in by itself when everything passes.`
      case 'queue':
        return `${now().why} ${closes()}`.trim()
      case 'merge':
        return closes()
      default:
        return now().why || `It can’t go into ${base} from here yet.`
    }
  }
  const label = () => {
    switch (now().step) {
      case 'rerun':
        return 'Run again, then merge'
      case 'auto':
        return 'Merge when it passes'
      case 'queue':
        return 'Put it in the queue'
      default:
        return method() === 'merge' ? 'Merge' : `${wayName(method())} and merge`
    }
  }
  const waits = () => now().step === 'auto' || now().step === 'rerun'
  const go = async () => {
    if (busy()) return
    setBusy(true)
    const { step } = now()
    // All that failed, each run once: with one left out it would wait for ever.
    const broken = brokenRuns(pull())
    const went = await merge(card(), {
      method: method(),
      sha: props.seen.sha(),
      base: props.seen.base(),
      deleteBranch: step === 'merge' && own() && drop(),
      auto: step === 'auto' || step === 'rerun',
    })
    if (went === 'later' && step === 'rerun')
      await Promise.all(broken.map(({ run, name }) => runAgain(card(), run, name)))
    setBusy(false)
    if (!went) return
    if (here()) props.onDone()
    props.onSent?.(went)
  }
  return (
    <Column gap={14} padding={[0, 0, 16, 0]}>
      <Text testTag="merge-say" tone="muted" visible={!!text()}>
        {text()}
      </Text>
      <Show
        when={now().step !== 'no'}
        fallback={
          <Button width={-1} kind="outline" onPress={props.onDone}>
            Close
          </Button>
        }
      >
        <Show when={now().step !== 'queue'}>
          <Segmented visible={ways().length > 1} options={ways().map(wayName)} selected={way()} onSelect={setWay} />
          <Text role="small" tone="muted">
            {waySay(method(), commits(), pull().base)}
          </Text>
        </Show>
        <Checkbox
          testTag="drop-branch"
          visible={now().step === 'merge' && own()}
          checked={drop()}
          text={`Delete the branch ${pull().head}`}
          onChange={setDrop}
        />
        <Text testTag="later-pushes" role="small" tone="muted" visible={waits()}>
          What is pushed until then goes in too, once it passes.
        </Text>
        <Moved seen={props.seen} />
        <Act
          testTag="merge-go"
          about={props.seen.about()}
          width={-1}
          kind="primary"
          loading={busy()}
          enabled={props.seen.ready()}
          onPress={() => void go()}
        >
          {label()}
        </Act>
      </Show>
    </Column>
  )
}

export const pullMenu = (item: Item, reload: () => unknown): MenuItem[] => {
  const card = item.card
  const mine = pullOf(item).myReview
  const items: MenuItem[] = [
    [
      'Give it to an agent',
      'bot',
      () => giveToAgent(card, item.body, `${pullOf(item).head}, into ${pullOf(item).base}`),
    ],
    ['Copy the link', 'link', () => copy(card.url, 'The link is')],
    ['Copy the branch', 'git-branch', () => copy(pullOf(item).head, 'The branch is')],
    ['Open on GitHub', 'external-link', () => iii.openUrl(card.url)],
    ['Read it again', 'refresh-cw', reload],
  ]
  if (card.state === 'OPEN' && item.can.ready && !facts(item).draft && !pullOf(item).inQueue)
    items.push(['Make it a draft again', 'pen-line', () => backToDraft(card)])
  if (mine && card.state === 'OPEN') {
    items.push([
      mine.approved ? 'Take your approval back' : 'Take your review back',
      'undo-2',
      () => dismissMine(card, mine.id, mine.approved),
      true,
    ])
  }
  return items
}
