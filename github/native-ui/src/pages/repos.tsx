/**
 * What waits for the person, by repository (G11 A): one that fails on top,
 * how many wait and the way through them, then each repository with its own.
 */

import {
  type Accessor,
  Avatar,
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  Icon,
  IconButton,
  iii,
  type JSX,
  ListRow,
  type NodeRef,
  Page,
  Row,
  Sheet,
  Show,
  Spinner,
  Switch,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import { type MenuItem, menu, open, runAgain } from '../actions'
import { type Card as GitHubCard, type Item, keyOf, type Pending, type Ref } from '../model/api'
import { count, endsOf, listed, same, shortRepo, unread } from '../model/say'
import { stillIn } from '../seen'
import {
  forgetRerun,
  itemSlot,
  keepSettings,
  type Paged,
  type Reading,
  type Rerun,
  ready,
  recentSlot,
  rerunOf,
  reruns,
  rerunsOf,
  settings,
  usePages,
  useSlot,
} from '../store'
import { Act, isWide, KeptBack, keptSaid, LateLine, LoadMore, nothingWaits, Waiting } from '../ui'
import { DeskPage } from './desk'
import { Peek, quick } from './peek'
import { Find, type Looking, Sections, Steps, useSections } from './sections'

export function ReposPage() {
  const pending = usePages()
  const by = useSections(pending)
  const [choosing, setChoosing] = createSignal(false)
  const choose = () => (
    <Choose
      open={choosing()}
      shown={(pending.value()?.repos ?? []).map((r) => r.repo)}
      onClose={() => setChoosing(false)}
    />
  )
  let more: NodeRef | undefined
  /** `own`: what the page that shows has besides. */
  const actions = (own: () => MenuItem[] = () => []) => (
    <>
      <IconButton
        testTag="find"
        icon={by.finding() ? 'x' : 'search'}
        label={by.finding() ? 'Stop searching' : 'Search'}
        onPress={by.find}
      />
      <IconButton
        testTag="more"
        ref={more}
        icon="ellipsis-vertical"
        label="More"
        onPress={() =>
          void menu(more ?? null, 'GitHub', '', [
            ...own(),
            ['Choose repositories', 'folder-git-2', () => setChoosing(true)],
            [
              settings().quiet ? 'Show quiet ones too' : 'Hide quiet ones',
              'list-filter',
              () => keepSettings({ quiet: !settings().quiet }),
            ],
            ['Read GitHub again', 'refresh-cw', () => pending.load(true)],
          ])
        }
      />
    </>
  )
  return (
    <Show
      when={isWide()}
      fallback={
        <Phone of={pending} by={by} actions={actions()}>
          {choose()}
        </Phone>
      }
    >
      <DeskPage of={pending} by={by} actions={actions}>
        {choose()}
      </DeskPage>
    </Show>
  )
}

function Phone(props: { of: Paged; by: Looking; actions: JSX.Element; children?: JSX.Element }) {
  const [peeked, setPeeked] = createSignal<GitHubCard | null>(null)
  const all = createMemo(() => (props.of.value()?.repos ?? []).flatMap((r) => r.items))
  createEffect(() => {
    if (!props.of.value()) setPeeked(null)
  })
  return (
    <Page title="GitHub" actions={props.actions}>
      <Show when={props.by.finding()}>
        <Find by={props.by} />
      </Show>
      <Show when={ready() && props.of.value()} fallback={<Waiting of={props.of} />}>
        {(p: Accessor<Pending>) => (
          <>
            <Show when={!props.by.finding()}>
              <Hero of={props.of} pending={p()} items={all()} />
            </Show>
            <Steps by={props.by} />
            <Sections
              testTag="repos"
              of={props.of}
              by={props.by}
              groups={props.by.groups()}
              onPress={(c) => (quick(c) ? setPeeked(c) : open(c))}
              header={
                <Column>
                  <LateLine of={props.of} />
                  <KeptBack problems={p().problems} />
                  <Show when={!props.by.some()}>
                    <Column padding={[4, 16]}>
                      <Failing items={all()} kept={p().kept} />
                    </Column>
                  </Show>
                </Column>
              }
              footer={<LoadMore of={props.of} />}
            />
          </>
        )}
      </Show>
      <Peek
        card={peeked()}
        me={props.of.value()?.viewer ?? null}
        list={props.of}
        now={(c) => stillIn(props.of.value(), c)}
        onClose={() => setPeeked(null)}
      />
      {props.children}
    </Page>
  )
}

/** How many wait, and the way through them one by one. */
function Hero(props: { of: Reading<Pending>; pending: Pending; items: GitHubCard[] }) {
  const none = () => nothingWaits(props.of)
  const n = () => props.items.length
  const places = () => props.pending.repos.filter((r) => r.items.length).length
  return (
    <Row gap={12} align="center" padding={[4, 16, 12, 16]}>
      <Column weight={1}>
        <Text testTag="hero" role="display" maxLines={2}>
          {n() ? `${n()} ${n() === 1 ? 'waits' : 'wait'} for you` : none().title}
        </Text>
        <Text testTag="hero-under" tone="muted">
          {keptSaid(props.of) ||
            (n()
              ? `in ${count(places(), 'repository', 'repositories')}${props.pending.leftOut ? `. ${unread(props.pending)}` : ''}`
              : none().detail)}
        </Text>
      </Column>
      <Button testTag="go-through" kind="primary" visible={n() > 0} onPress={() => void iii.nav.push('next')}>
        Go through them
      </Button>
    </Row>
  )
}

/** The first of the person's own that a check stops: run it again from here, and see how it ends. */
function Failing(props: { items: GitHubCard[]; kept: boolean }) {
  const broken = createMemo(() => props.items.find((c) => c.waits?.reason === 'checks' && c.pr?.checks.broken.length))
  // Whether it goes well is only known here while somebody looks.
  const asked = createMemo<Rerun | undefined>((before) => {
    const now = reruns()[reruns().length - 1]
    return now ?? (before && reruns().includes(before) ? before : undefined)
  })
  return (
    <Show
      when={asked()}
      keyed
      fallback={
        <Show when={broken()}>
          {(c: Accessor<GitHubCard>) => {
            const check = () => c().pr?.checks.broken[0]
            return (
              <Card testTag="failing" tone="danger" padding={[4, 6, 4, 14]}>
                <Row gap={12} align="center">
                  <Icon name="circle-alert" tone="danger" size={18} />
                  <Text role="strong" maxLines={2} weight={1} padding={[12, 0]} onPress={() => open(c())}>
                    {`${check()?.name ?? 'A check'} failed on #${c().number}`}
                  </Text>
                  <Act
                    testTag="run-again"
                    about={`${keyOf(c())} ${check()?.run}`}
                    kind="outline"
                    small
                    visible={!!check()?.run}
                    enabled={!props.kept}
                    onPress={() => void runAgain(c(), check()?.run as number, check()?.name ?? 'the check')}
                  >
                    Run again
                  </Act>
                </Row>
              </Card>
            )
          }}
        </Show>
      }
    >
      {(a) => <Again asked={a} />}
    </Show>
  )
}

/** A check that was asked to run again, until it says how it went. */
export function Again(props: { asked: Rerun; quiet?: boolean }) {
  const item = useSlot(() => itemSlot(props.asked))
  const state = createMemo(() => againState(props.asked, item))
  const checks = () => item.value()?.card.pr?.checks
  const say = () =>
    state() === 'running'
      ? `${runAgainText(props.asked)} on #${props.asked.number}`
      : state() === 'failed'
        ? `${props.asked.name} failed again on #${props.asked.number}`
        : state() === 'silent'
          ? `GitHub shows no new run of ${props.asked.name} on #${props.asked.number}`
          : `#${props.asked.number} passed its ${count(checks()?.total ?? 0, 'check')}`
  return (
    <Card
      testTag="again"
      tone={state() === 'failed' ? 'danger' : state() === 'silent' ? 'warning' : 'default'}
      padding={[4, 6, 4, 14]}
    >
      <Row gap={12} align="center">
        <Show
          when={state() === 'running'}
          fallback={
            <Icon
              name={state() === 'passed' ? 'circle-check' : 'circle-alert'}
              tone={state() === 'failed' ? 'danger' : state() === 'silent' ? 'warning' : 'success'}
              size={18}
            />
          }
        >
          <Spinner size={16} />
        </Show>
        <Text role="strong" maxLines={2} weight={1} padding={[12, 0]} onPress={() => open(props.asked)}>
          {say()}
        </Text>
        <Show
          when={state() === 'running'}
          fallback={
            <Button
              testTag="again-open"
              kind={state() === 'passed' ? 'primary' : 'outline'}
              small
              onPress={() => {
                for (const a of rerunsOf(props.asked)) forgetRerun(a.run)
                open(props.asked)
              }}
            >
              Open
            </Button>
          }
        >
          <Timestamp at={props.asked.at} style="elapsed" role="codeSmall" tone="muted" />
        </Show>
      </Row>
    </Card>
  )
}

/** `unit runs again`, `unit and e2e run again`. */
export const runAgainText = (r: Ref): string => {
  const names = rerunsOf(r).map((a) => a.name)
  return `${listed(names)} ${names.length > 1 ? 'run' : 'runs'} again`
}

const AGAIN = ['running', 'failed', 'silent', 'passed'] as const
type Again = (typeof AGAIN)[number]
/** What the first reading after a run was asked for still showed of the old one, by the run. */
const seen = new Map<number, { taken: number; at: number; old: string }>()

/**
 * How a run asked for stands, from what was read after GitHub took it. For
 * some seconds it still shows the old result: it failed again only once that
 * one is another. `silent`: two minutes, and GitHub shows nothing new.
 */
function runState(a: Rerun, item: Reading<Item>): Again {
  const v = item.value()
  const checks = v?.card.pr?.checks
  if (!v || !checks || a.taken === null || item.order() < a.taken) return 'running'
  if (checks.running) return 'running'
  if (!checks.broken.some((b) => b.run === a.run)) return 'passed'
  const ends = endsOf(v, a.run)
  const first = seen.get(a.run)
  if (first?.taken !== a.taken) {
    seen.set(a.run, { taken: a.taken, at: v.readAt ?? 0, old: a.old ?? ends })
    return a.old !== null && a.old !== ends ? 'failed' : 'running'
  }
  if (first.old !== ends) return 'failed'
  return (v.readAt ?? 0) - first.at < 120_000 ? 'running' : 'silent'
}
/** The same for all the runs of an item that were asked for. It passed once none of its checks is broken. */
export function againState(r: Ref, item: Reading<Item>): Again {
  const all = rerunsOf(r).map((a) => runState(a, item))
  const now = AGAIN.find((s) => all.includes(s)) ?? 'running'
  const checks = item.value()?.card.pr?.checks
  return now === 'passed' && checks && checks.failed + checks.cancelled ? 'failed' : now
}

/** Which repositories the first page shows. */
function Choose(props: { open: boolean; shown: string[]; onClose: () => void }) {
  return (
    <Sheet testTag="choose" open={props.open} title="Repositories on this page" onDismiss={props.onClose}>
      <Show when={props.open}>
        <Chooser shown={props.shown} onDone={props.onClose} />
      </Show>
    </Sheet>
  )
}

function Chooser(props: { shown: string[]; onDone: () => void }) {
  const known = useSlot(recentSlot)
  const [on, setOn] = createSignal<readonly string[]>(settings().repos ?? props.shown)
  const [added, setAdded] = createSignal<readonly string[]>([])
  const [typed, setTyped] = createSignal('')
  const has = (repo: string) => on().some((r) => same(r, repo))
  const all = createMemo(() => {
    const names = [...props.shown, ...added(), ...(settings().repos ?? []), ...(known.value() ?? []).map((k) => k.repo)]
    return names.filter((n, i) => names.findIndex((m) => same(m, n)) === i)
  })
  const shown = () => {
    const q = typed().trim().toLowerCase()
    return q ? all().filter((r) => r.toLowerCase().includes(q)) : all().slice(0, 40)
  }
  const other = () => {
    const name = typed().trim()
    return /^(?!-|\.{1,2}\/)[\w.-]+\/(?!-|\.{1,2}$)[\w.-]+$/.test(name) && !all().some((r) => same(r, name))
      ? name
      : null
  }
  const flip = (repo: string) => setOn(has(repo) ? on().filter((r) => !same(r, repo)) : [...on(), repo])
  const totals = (repo: string) => {
    const k = known.value()?.find((x) => same(x.repo, repo))
    return k ? `${count(k.prs, 'pull request')} · ${count(k.issues, 'issue')}` : null
  }
  const done = () => {
    keepSettings({ repos: on().length ? on().slice(0, 30) : null })
    props.onDone()
  }
  return (
    <Column gap={12} padding={[0, 0, 16, 0]}>
      <TextField
        testTag="repo-name"
        leadingIcon="search"
        placeholder="owner/name"
        value={typed()}
        clearable
        autocorrect={false}
        onChange={setTyped}
      />
      <Column>
        <Show when={other()}>
          {(name: Accessor<string>) => (
            <ListRow
              testTag="add-repo"
              title={name()}
              subtitle="Follow this one too"
              icon="plus"
              onPress={() => {
                const repo = name()
                setTyped('')
                setOn([...on(), repo])
                setAdded([repo, ...added()])
              }}
            />
          )}
        </Show>
        <For each={shown()}>
          {(repo) => (
            <ListRow
              title={repo}
              subtitle={totals(repo)}
              leading={<Avatar name={shortRepo(repo)} shape="rounded" size={36} />}
              trailing={
                <Switch testTag={`follow-${repo}`} a11yLabel={repo} checked={has(repo)} onChange={() => flip(repo)} />
              }
            />
          )}
        </For>
        <Show when={!known.value() && !known.error()}>
          <Spinner padding={12} alignSelf="center" />
        </Show>
      </Column>
      <Text role="small" tone="muted" visible={on().length > 30}>
        Only the first 30 are followed.
      </Text>
      <Row gap={10}>
        <Button
          testTag="any-repo"
          weight={1}
          kind="outline"
          visible={settings().repos !== null}
          onPress={() => {
            keepSettings({ repos: null })
            props.onDone()
          }}
        >
          Where I work
        </Button>
        <Button testTag="chosen" weight={1} kind="primary" onPress={done}>
          Done
        </Button>
      </Row>
    </Column>
  )
}

export const rerunning = (r: Ref): boolean => !!rerunOf(r)
