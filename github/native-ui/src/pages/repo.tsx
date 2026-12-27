/** One repository (G12): what goes out next, its pull requests and issues, and how to open an issue. */

import type { JsonObject } from '@iii-dev/native-ui'
import {
  type Accessor,
  Button,
  Card,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  IconButton,
  iii,
  List,
  ListRow,
  lastPerKey,
  Meter,
  type NodeRef,
  onCleanup,
  Page,
  Row,
  Scroll,
  Segmented,
  Sheet,
  Show,
  Spinner,
  Switch,
  Text,
  TextField,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { cardMenu, createIssue, type MenuItem, menu, open } from '../actions'
import { type Card as GitHubCard, keyOf, type Milestone, type Overview, type Pending, type Person } from '../model/api'
import { count, dueText, hueOf, isMe, kindIcon, listed, nameOf, same, why } from '../model/say'
import { choicesSlot, overviewSlot, type Reading, usePending, useSlot, useWords, whoOn } from '../store'
import { Act, KeptBack, LateLine, Read, Trouble, useHere } from '../ui'
import { Peek, quick } from './peek'
import { matches } from './sections'

interface ThingRow {
  key: string
  icon: string
  tone: Tone
  /** Of the line under the title: a colour only for what asks for something. */
  under: Tone
  title: string
  detail: string
  said: string
  talked: boolean
  at: number | null
}

const FILTERS = ['For you', 'Mine', 'Failing', 'Ready'] as const
type Filter = (typeof FILTERS)[number]
const passes = (f: Filter, c: GitHubCard, me: Person): boolean =>
  f === 'For you'
    ? !!c.waits
    : f === 'Mine'
      ? isMe(c.author, me) || c.assignees.some((a) => isMe(a, me))
      : f === 'Failing'
        ? !!c.pr && c.pr.checks.failed + c.pr.checks.cancelled > 0
        : !!c.pr?.ready

const row = (c: GitHubCard, me: Person): ThingRow => {
  const said = why(c, me)
  const labels = c.kind === 'issue' ? c.labels.slice(0, 2).map((l) => l.name) : []
  return {
    key: keyOf(c),
    icon: kindIcon(c.kind),
    tone: said.tone === 'default' ? 'muted' : said.tone,
    under: said.tone === 'danger' || said.tone === 'warning' || said.tone === 'success' ? said.tone : 'muted',
    title: c.title,
    detail: [`#${c.number}`, nameOf(c.author), said.text, ...labels].filter(Boolean).join(' · '),
    said: c.comments ? String(c.comments) : '',
    talked: c.comments > 0,
    at: c.updated ?? c.created,
  }
}

/** The one that goes out next: open, with something in it, the nearest date first. */
export const nextOut = (all: readonly Milestone[]): Milestone | null =>
  [...all].filter((m) => m.open > 0).sort((a, b) => (a.due ?? Number.MAX_VALUE) - (b.due ?? Number.MAX_VALUE))[0] ??
  null

export function RepoPage(props: { params: JsonObject }) {
  const [name, setName] = createSignal(String(props.params.repo ?? ''))
  const [kind, setKind] = createSignal<'pr' | 'issue'>(props.params.tab === 'issues' ? 'issue' : 'pr')
  const [query, setQuery] = createSignal('')
  const [asked, setAsked] = createSignal('')
  const [closed, setClosed] = createSignal(false)
  const [on, setOn] = createSignal<readonly string[]>([])
  const [release, setRelease] = createSignal<string | null>(
    typeof props.params.milestone === 'string' ? props.params.milestone : null,
  )
  const [writing, setWriting] = createSignal(false)
  const [peeked, setPeeked] = createSignal<GitHubCard | null>(null)

  const main = useSlot(() => overviewSlot(name(), {}))
  createEffect(() => {
    if (!main.value()) setPeeked(null)
  })
  // What is closed, or more than the first page has: GitHub looks for it.
  const partly = () => {
    const o = main.value()
    return !!o && (kind() === 'pr' ? o.prsTotal > o.prs.length : o.issuesTotal > o.issues.length)
  }
  const looks = () => closed() || (partly() && !!asked())
  const found = useSlot(() =>
    looks() ? overviewSlot(name(), { closed: closed(), search: asked() || undefined }) : null,
  )
  createEffect(() => {
    const q = query().trim()
    const wait = setTimeout(() => setAsked(q.length > 1 ? q : ''), 600)
    onCleanup(() => clearTimeout(wait))
  })
  const shown = (): Reading<Overview> => (looks() ? found : main)
  const cards = createMemo(() => {
    const o = shown().value()
    if (!o) return []
    const all = kind() === 'pr' ? o.prs : o.issues
    const local = looks() && asked() === query().trim() ? '' : query()
    return all.filter(
      (c) =>
        matches(c, local, o.viewer) &&
        (!release() || c.milestone === release()) &&
        on().every((f) =>
          (FILTERS as readonly string[]).includes(f)
            ? passes(f as Filter, c, o.viewer)
            : c.labels.some((l) => l.name === f),
        ),
    )
  })
  const rows = createList<ThingRow>({ key: 'key' })
  createEffect(() =>
    rows.set(
      lastPerKey(
        cards().map((c) => row(c, shown().value()?.viewer as Person)),
        'key',
      ),
    ),
  )

  const labels = () => {
    const o = main.value()
    const all = (kind() === 'pr' ? o?.prs : o?.issues) ?? []
    const seen = new Map<string, string>()
    for (const c of all) for (const l of c.labels) if (l.name !== release()) seen.set(l.name, l.color)
    return [...seen].slice(0, 12)
  }
  const flip = (f: string) => setOn(on().includes(f) ? on().filter((x) => x !== f) : [...on(), f])
  const reset = () => {
    setOn([])
    setQuery('')
    setClosed(false)
    setRelease(null)
  }
  const go = (tab: 'pr' | 'issue') => {
    setKind(tab)
    setOn([])
  }
  const known = usePending()
  let switcher: NodeRef | undefined
  const change = () => {
    const all = (known.value()?.repos ?? []).map((r) => r.repo).filter((r) => !same(r, name()))
    const items: MenuItem[] = all.map((r) => [
      r,
      'folder-git-2',
      () => {
        reset()
        setKind('pr')
        setName(r)
      },
    ])
    return menu(switcher ?? null, name(), 'Another repository', [
      ...items,
      ['Open on GitHub', 'external-link', () => iii.openUrl(main.value()?.url || `https://github.com/${name()}`)],
    ])
  }
  const writes = () => !!main.value()?.hasIssues && !main.value()?.archived
  const card = (r: ThingRow) => cards().find((c) => keyOf(c) === r.key)
  const press = (r: ThingRow) => {
    const c = card(r)
    if (!c) return
    if (c.state === 'OPEN' && quick(c)) setPeeked(c)
    else open(c)
  }
  const total = () => (kind() === 'pr' ? shown().value()?.prsTotal : shown().value()?.issuesTotal) ?? 0
  const read = () => (kind() === 'pr' ? shown().value()?.prs : shown().value()?.issues)?.length ?? 0
  const thing = () => (kind() === 'pr' ? 'pull request' : 'issue')
  const [pulling, setPulling] = createSignal(false)

  return (
    <Page
      title={name()}
      subtitle={main.value()?.archived ? 'Archived: nothing changes here' : undefined}
      actions={
        <Row gap={8} align="center">
          <Button
            testTag="new-issue"
            kind="outline"
            small
            icon="plus"
            visible={writes()}
            onPress={() => setWriting(true)}
          >
            New issue
          </Button>
          <IconButton
            testTag="switch-repo"
            ref={switcher}
            icon="chevrons-up-down"
            label="Another repository"
            onPress={() => void change()}
          />
        </Row>
      }
    >
      <Read of={main}>
        {(o: Accessor<Overview>) => (
          <List
            testTag="things"
            weight={1}
            source={rows}
            refreshing={pulling()}
            onRefresh={() => {
              setPulling(true)
              void shown()
                .load(true)
                .finally(() => setPulling(false))
            }}
            header={
              <Column>
                <LateLine of={shown()} />
                <KeptBack problems={shown().value()?.problems} />
                <Show when={!closed() && nextOut(o().milestones)}>
                  {(m: Accessor<Milestone>) => (
                    <Column padding={[14, 16, 0, 16]}>
                      <Out
                        milestone={m()}
                        left={[...o().prs, ...o().issues].filter((c) => c.milestone === m().title)}
                        me={o().viewer}
                        readAt={o().readAt}
                        on={release() === m().title}
                        flip={() => setRelease(release() === m().title ? null : m().title)}
                      />
                    </Column>
                  )}
                </Show>
                <Column gap={12} padding={[14, 16, 10, 16]}>
                  <Segmented
                    testTag="kind"
                    options={[`Pull requests ${o().openPrs}`, ...(o().hasIssues ? [`Issues ${o().openIssues}`] : [])]}
                    selected={kind() === 'pr' ? 0 : 1}
                    onSelect={(i) => go(i === 0 ? 'pr' : 'issue')}
                  />
                  <TextField
                    testTag="search"
                    leadingIcon="search"
                    placeholder={kind() === 'pr' ? 'A title, a number, a person' : 'A title, a word inside, a person'}
                    value={query()}
                    clearable
                    autocorrect={false}
                    imeAction="search"
                    onChange={setQuery}
                    onSubmit={() => setAsked(query().trim())}
                  />
                </Column>
                <Scroll axis="horizontal" gap={8} padding={[0, 16, 12, 16]} testTag="filters">
                  <Chip
                    testTag="closed"
                    selected
                    text={closed() ? 'Closed' : 'Open'}
                    icon="chevrons-up-down"
                    onPress={() => {
                      setOn([])
                      setClosed(!closed())
                    }}
                  />
                  <Show when={!closed()}>
                    <For each={kind() === 'pr' ? FILTERS : FILTERS.slice(0, 2)}>
                      {(f) => (
                        <Chip testTag={`filter-${f}`} text={f} selected={on().includes(f)} onPress={() => flip(f)} />
                      )}
                    </For>
                    <For each={labels()}>
                      {([l, color]) => (
                        <Chip
                          testTag={`label-${l}`}
                          text={l}
                          hue={hueOf(color)}
                          selected={on().includes(l)}
                          onPress={() => flip(l)}
                        />
                      )}
                    </For>
                  </Show>
                </Scroll>
                <Divider />
              </Column>
            }
            templates={[
              (r) => (
                <ListRow
                  title={r.title}
                  titleLines={2}
                  subtitle={r.detail}
                  subtitleTone={r.under}
                  leading={<Icon name={r.icon} size={18} tone={r.tone} />}
                  trailing={
                    <Row gap={8} align="center">
                      <Row gap={3} align="center" visible={r.talked}>
                        <Icon name="message-square" size={13} tone="faint" />
                        <Text role="codeSmall" tone="muted" text={r.said} />
                      </Row>
                      <Timestamp at={r.at} style="short" role="codeSmall" tone="muted" />
                    </Row>
                  }
                  onPress={press}
                  onLongPress={(item: ThingRow) => {
                    const c = card(item)
                    if (c) void cardMenu(c)
                  }}
                />
              ),
            ]}
            footer={
              <Text
                testTag="more"
                role="small"
                tone="muted"
                padding={[12, 16, 24, 16]}
                visible={read() > 0 && total() > read()}
              >
                {`These are the ${read()} newest of ${total()}. Search finds the others.`}
              </Text>
            }
            empty={
              <Show
                when={shown().value()}
                fallback={
                  <Show when={shown().error()} fallback={<Spinner padding={32} alignSelf="center" />}>
                    {(p: Accessor<import('../model/api').Problem>) => (
                      <Trouble problem={p()} retry={() => void shown().load(true)} />
                    )}
                  </Show>
                }
              >
                <EmptyState
                  testTag="empty"
                  icon="inbox"
                  title={
                    query().trim()
                      ? 'Nothing with that'
                      : closed()
                        ? 'Nothing closed yet'
                        : 'Nothing with these filters'
                  }
                  description={
                    query().trim()
                      ? `No ${thing()} here says “${query().trim()}”.`
                      : total() > read()
                        ? `Among the ${read()} newest of ${total()}. Search finds the others.`
                        : `${name()} has ${count(kind() === 'pr' ? o().openPrs : o().openIssues, `open ${thing()}`)}.`
                  }
                  actions={
                    <Button
                      testTag="show-all"
                      small
                      visible={closed() || !!query().trim() || !!on().length || !!release()}
                      onPress={reset}
                    >
                      Show all that are open
                    </Button>
                  }
                />
              </Show>
            }
          />
        )}
      </Read>
      <Peek
        card={peeked()}
        me={shown().value()?.viewer ?? null}
        list={main}
        now={(c) => {
          const o = main.value()
          return o ? [...o.prs, ...o.issues].find((x) => x.number === c.number) : c
        }}
        onClose={() => setPeeked(null)}
      />
      <Sheet testTag="writing" open={writing()} title={`New issue in ${name()}`} onDismiss={() => setWriting(false)}>
        <Show when={writing()}>
          <NewIssue
            repo={name()}
            triage={!!main.value()?.canTriage}
            onDone={() => {
              setWriting(false)
              reset()
              go('issue')
            }}
          />
        </Show>
      </Sheet>
    </Page>
  )
}

/** What goes out next: how much of it is in, and what is not. Touched, the list keeps to it. */
function Out(props: {
  milestone: Milestone
  left: GitHubCard[]
  me: Person
  readAt: number | null
  on: boolean
  flip: () => void
}) {
  const m = () => props.milestone
  const left = () => {
    const names = props.left.map((c) => `#${c.number}`)
    const more = m().open - Math.min(names.length, 3)
    if (!names.length) return `${m().open} left`
    return `Left: ${more > 0 ? `${names.slice(0, 3).join(', ')} and ${more} more` : listed(names.slice(0, 3))}`
  }
  return (
    <Card testTag="release" selected={props.on} padding={14} gap={8} onPress={props.flip}>
      <Row gap={12} align="center">
        <Text role="strong" weight={1} maxLines={1}>
          {`${m().title}${m().due ? `, ${dueText(m().due as number, props.readAt)}` : ''}`}
        </Text>
        <Text role="small" tone="muted">
          {`${m().closed} of ${m().open + m().closed} in`}
        </Text>
      </Row>
      <Meter
        values={[m().closed, props.left.filter((c) => why(c, props.me).tone === 'danger').length]}
        tones={['success', 'danger']}
        labels={['In', 'Stopped']}
        max={m().open + m().closed}
        thickness={6}
      />
      <Text role="small" tone="muted" maxLines={2}>
        {props.on ? 'Only what is left. Touch again for all.' : left()}
      </Text>
    </Card>
  )
}

/** `among`: whose repositories one chooses from, with `repo` picked; without it, it goes in `repo`. */
export function NewIssue(props: { repo: string; among?: Reading<Pending>; triage: boolean; onDone: () => void }) {
  const about = props.among ? '' : props.repo
  const [at, setAt] = createSignal(props.repo)
  const [title, setTitle, sendTitle, going] = useWords(at, `title ${about}`)
  const [body, setBody, sendBody] = useWords(at, `issue ${about}`)
  // The words stay with the repository they are for: an issue meant for a private one opens in no other.
  const [kept, keep] = useWords(at, `in ${about}`)
  if (!title() && !body()) keep('')
  const repos = () => (props.among?.value()?.repos ?? []).map((r) => r.repo)
  /** '' when it can no longer be chosen, and the person says where, or while nobody knows. */
  const where = () => {
    const repo = kept() || at()
    return !props.among || repos().some((r) => same(r, repo)) ? repo : ''
  }
  const typed = (write: (text: string) => void) => (text: string) => {
    keep(kept() || at())
    write(text)
  }
  const choices = useSlot(() => (props.triage && where() ? choicesSlot(where()) : null))
  const [labels, setLabels] = createSignal<readonly string[]>([])
  const [mine, setMine] = createSignal(false)
  const flip = (l: string) => setLabels(labels().includes(l) ? labels().filter((x) => x !== l) : [...labels(), l])
  // What one picked is not what the next one wants.
  createEffect((was?: string) => {
    const who = whoOn(at())
    if (was && was !== who) {
      setLabels([])
      setMine(false)
    }
    return who
  })
  const here = useHere()
  const create = async () => {
    const repo = where()
    if (!repo || !title().trim()) return
    const [picked, own] = [[...labels()], mine()]
    let number: number | null = null
    await sendTitle((title) =>
      sendBody(async (body) => {
        number = await createIssue(repo, { title, body, labels: picked, mine: own })
        return number !== null
      }),
    )
    if (number === null) return
    if (here()) props.onDone()
    if (!number) return iii.ui.toast(`Created in ${repo}`, 'success')
    if (await iii.ui.toast(`Created ${repo} #${number}`, { kind: 'success', action: 'Open' })) open({ repo, number })
  }
  return (
    <Column gap={12} padding={[0, 0, 16, 0]}>
      <Show when={props.among}>
        <Read of={props.among as Reading<Pending>}>
          <Row gap={8} wrap>
            <For each={repos().filter((r, i) => i < 12 || same(r, where()) || same(r, props.repo))}>
              {(r) => (
                <Chip
                  testTag={`in-${r}`}
                  selected={same(r, where())}
                  onPress={() => {
                    setLabels([])
                    setAt(r)
                    keep(r)
                  }}
                >
                  {r}
                </Chip>
              )}
            </For>
          </Row>
          <Text testTag="issue-where" role="small" tone="warning" visible={!where()}>
            Pick a repository: the one it was for is not in the list.
          </Text>
        </Read>
      </Show>
      <TextField
        testTag="issue-title"
        placeholder="What is wrong, in one line"
        value={title()}
        autofocus
        onChange={typed(setTitle)}
      />
      <TextField
        testTag="issue-body"
        placeholder="What you did, what you saw, what you expected"
        value={body()}
        lines={4}
        onChange={typed(setBody)}
      />
      <Show when={choices.value()?.labels.length}>
        <Row gap={8} wrap testTag="issue-labels">
          <For each={choices.value()?.labels.slice(0, 16)}>
            {(l) => (
              <Chip
                testTag={`put-${l.name}`}
                text={l.name}
                hue={hueOf(l.color)}
                selected={labels().includes(l.name)}
                onPress={() => flip(l.name)}
              />
            )}
          </For>
        </Row>
      </Show>
      <Switch testTag="issue-mine" visible={props.triage} label="Give it to me" checked={mine()} onChange={setMine} />
      <Act
        testTag="create-issue"
        width={-1}
        kind="primary"
        loading={going()}
        enabled={!!where() && !!title().trim()}
        onPress={() => void create()}
      >
        Create issue
      </Act>
    </Column>
  )
}
