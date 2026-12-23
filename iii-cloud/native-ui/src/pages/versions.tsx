/** What is where: every commit of a project across its environments, or every project in one environment. */

import {
  Button,
  Column,
  createMemo,
  createSignal,
  Divider,
  For,
  type Hue,
  Icon,
  iii,
  type JSX,
  type JsonObject,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Spacer,
  Spinner,
  StatusDot,
  Text,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { pullRequest } from '../actions'
import type { Commit, Env, Project } from '../model/api'
import { type Had, inWords, lackingFor, type Uneven as Odd, unevenOf, type Values } from '../model/values'
import { aheadOf, between, inOrder, isGoing, type Place, placeOf, type Ready, skipped } from '../model/versions'
import { and, many, titleOf, why } from '../model/words'
import { commitsAsk, FN, useRead, useReads, useWorld, valuesAsk, type World } from '../store'
import { Gate } from '../ui/gate'
import { openEnv, readyTitle } from '../ui/need'
import { Each, EnvTag, Heading, huesOf, room, Silence, StateMark } from '../ui/parts'
import { Block, type ReleaseState, ReleaseTag } from '../ui/release'
import { WayUp } from '../ui/up'

const LOOK: Record<Place, 'top' | 'stem' | ReleaseState | null> = {
  serves: 'top',
  has: 'stem',
  coming: 'coming',
  missing: 'missing',
  failed: 'failed',
  unknown: null,
}
const SAYS: Record<Place, string> = {
  serves: 'serves this commit',
  has: 'has it',
  coming: 'gets it now',
  missing: 'doesn’t have it yet',
  failed: 'tried, and it didn’t go live',
  unknown: 'runs something else',
}

/** The branch that is ahead: where a commit comes first. */
export const leading = (project: Project): Env | null => {
  const ready = aheadOf(project)
  if (ready) return ready.from
  const live = project.envs.filter((e) => e.current && e.branch)
  return (
    [...live].sort((a, b) => (b.current?.finishedAt ?? 0) - (a.current?.finishedAt ?? 0))[0] ??
    project.envs.find((e) => e.branch) ??
    null
  )
}

export function VersionsPage(props: { params: JsonObject }) {
  const world = useWorld()
  return (
    <Page testTag="versions" title="What is where" top={<Silence world={world} />}>
      <Gate world={world}>
        <Versions world={world} only={typeof props.params.project === 'string' ? props.params.project : null} />
      </Gate>
    </Page>
  )
}

export function Versions(props: { world: World; only?: string | null }) {
  const [by, setBy] = createSignal(0)
  const hue = createMemo(() => huesOf(props.world.projects()))
  const projects = createMemo(() => {
    const only = props.world.projects().filter((p) => p.id === props.only)
    // The ones with something to take up come first: they are why a person looks.
    const ready = (p: Project) => Number(aheadOf(p) !== null)
    return only.length ? only : [...props.world.projects()].sort((a, b) => ready(b) - ready(a))
  })
  const names = createMemo(() => [...new Set(inOrder(props.world.envs()).map((e) => e.name))])
  const desk = () => room() === 'desk'
  /** On a desk every project has the same columns, so that a name is one line down the page. */
  const columns = createMemo(() => (desk() && !props.only && names().length <= 5 ? names() : null))
  const first = createMemo(() => projects().find((p) => aheadOf(p) !== null) ?? null)
  /** Each reading of values is several of iii cloud's: the first ones come by themselves, the others when asked for. */
  const compared = createMemo(
    () =>
      new Set(
        projects()
          .filter((p) => p.envs.length > 1)
          .slice(0, room() === 'phone' ? 2 : 4)
          .map((p) => p.id),
      ),
  )
  const board = (): JSX.Element => (
    <Scroll weight={1}>
      <Column gap={24} padding={room() === 'phone' ? [12, 16, 32, 16] : [24, 28, 32, 28]}>
        <Show when={!props.only}>
          <Row>
            <Segmented
              testTag="by"
              compact
              options={['By project', 'By environment']}
              selected={by()}
              onSelect={(i: number) => setBy(i)}
            />
          </Row>
        </Show>
        <Show
          when={by() === 0}
          fallback={
            <Each of={names()} id={(name) => name} first={2} step={1}>
              {(name) => <OneName name={name()} world={props.world} hue={hue()} />}
            </Each>
          }
        >
          <Each of={projects()} id={(p) => p.id} first={4} step={2}>
            {(p) => (
              <Board
                project={p()}
                hue={hue()(p().id)}
                world={props.world}
                columns={columns()}
                aside={desk() && p().id === first()?.id}
                compared={compared().has(p().id)}
              />
            )}
          </Each>
        </Show>
      </Column>
    </Scroll>
  )
  return (
    <Show when={desk() && by() === 0 && first()} fallback={board()}>
      {(p) => (
        <Row weight={1} align="stretch">
          {board()}
          <Divider vertical />
          <Take project={p()} projects={projects()} world={props.world} />
        </Row>
      )}
    </Show>
  )
}

/** The width beside the board, and what the board has left of the page: the host's own rail isn't in it. */
const TAKE = 348
const boardWidth = () => iii.env.width - TAKE - 60

/** On a desk, beside the board: what would go up, and what else isn't the same everywhere. */
function Take(props: { project: Project; projects: readonly Project[]; world: World }) {
  const ready = createMemo(() => aheadOf(props.project) as Ready)
  const list = useRead<readonly Commit[]>(() => commitsAsk(ready().from))
  const waiting = createMemo(() =>
    between(list().value ?? [], ready().from.current?.sha ?? null, ready().to.current?.sha ?? null),
  )
  const others = createMemo(() =>
    props.projects
      .filter((p) => p.repository)
      .slice(0, 12)
      .flatMap((project) => {
        const from = leading(project)
        return from ? [{ project, from }] : []
      }),
  )
  const lists = useReads<readonly Commit[]>(() => others().map((o) => commitsAsk(o.from)))
  const odd = createMemo(() =>
    others().flatMap(({ project, from }) => {
      const without = skipped(lists().get(`commits ${from.id}`)?.value ?? [], project)
      const production = inOrder(project.envs)[0]
      return without.map((env) => ({
        env: production,
        text: `${project.name}’s #${production.current?.number} isn’t on ${env.name}`,
      }))
    }),
  )
  return (
    <Column width={TAKE} testTag="take">
      <Scroll weight={1}>
        <Column gap={16} padding={20}>
          <Column gap={4}>
            <Heading title={`${props.project.name}, ${ready().from.name} to ${ready().to.name}`.toUpperCase()} />
            <Text role="title" maxLines={2}>
              {waiting().commits.length
                ? `${waiting().more ? 'More than ' : ''}${many(waiting().commits.length, 'commit')} to take`
                : 'Something new to take'}
            </Text>
          </Column>
          <For each={waiting().commits.slice(0, SHOWN)}>
            {(c) => (
              <Column gap={2}>
                <Text maxLines={2}>{c.message || c.sha.slice(0, 7)}</Text>
                <Row gap={4} align="center">
                  <Text role="small" tone="muted" maxLines={1}>
                    {c.author ? `${c.author},` : c.sha.slice(0, 7)}
                  </Text>
                  <Timestamp at={c.at} style="relative" role="small" tone="muted" />
                </Row>
              </Column>
            )}
          </For>
          <Show when={odd().length}>
            <Column gap={8} testTag="odd">
              <Heading title="ALSO NOT THE SAME" />
              <For each={odd()}>
                {(o) => (
                  <Text role="small" maxLines={2} onPress={() => openEnv(o.env)}>
                    {o.text}
                  </Text>
                )}
              </For>
            </Column>
          </Show>
        </Column>
      </Scroll>
      <Show when={pullRequest(ready())}>
        <Divider />
        <Column padding={16} gap={12}>
          <Lacking ready={ready()} world={props.world} at />
          <WayUp
            ready={ready()}
            commits={list().value}
            world={props.world}
            testTag={`take:${props.project.id}`}
            weight={1}
            told
          />
        </Column>
      </Show>
    </Column>
  )
}

/** How many commits a project shows: what is waiting, what production runs, and a little before it. */
const SHOWN = 12
/** On a desk: a commit in one line with who wrote it and when, and its columns right after it. */
const COMMIT = 460
const CELL = 148
/** The names of a project that are said before `And 3 more`. */
const NAMES = 6

function Board(props: {
  project: Project
  hue: Hue
  world: World
  /** The names of the columns; null: the project's own. */
  columns?: readonly string[] | null
  /** Whether the way up is said beside the board, and not under it. */
  aside?: boolean
  /** Whether its values are compared at once, and not when it is asked for. */
  compared?: boolean
}) {
  const p = () => props.project
  const envs = createMemo(() => inOrder(p().envs))
  const cells = createMemo((): readonly (Env | null)[] =>
    props.columns ? props.columns.map((name) => envs().find((e) => e.name === name) ?? null) : envs(),
  )
  const from = createMemo(() => (p().repository ? leading(p()) : null))
  const list = useRead<readonly Commit[]>(() => {
    const e = from()
    return e ? commitsAsk(e) : null
  })
  const ready = createMemo(() => aheadOf(p()))
  /** One line for a commit, and room beside its mark for the version and its time. */
  const wide = () => room() === 'desk' && cells().length <= 5
  const cell = () => (wide() ? CELL : cells().length > 3 ? 48 : 64)
  /** The commit has what the columns leave, and never so much that the eye loses its row. */
  const commit = () =>
    wide() ? { width: Math.min(COMMIT, Math.max(220, boardWidth() - cells().length * CELL)) } : { weight: 1 }
  /** Down to the oldest version that serves somewhere, and one more. */
  const rows = createMemo(() => {
    const all = list().value ?? []
    const serving = envs().map((e) => all.findIndex((c) => c.sha === e.current?.sha))
    const last = Math.max(0, ...serving)
    return all.slice(0, Math.min(SHOWN, last + 2)).map((commit, i) => ({ commit, i }))
  })
  const hidden = () => {
    const r = ready()
    const all = list().value
    if (!r || !all) return 0
    return Math.max(0, between(all, r.from.current?.sha ?? null, r.to.current?.sha ?? null).commits.length - SHOWN)
  }
  const Commit = (row: { of: Commit }) => (
    <Show
      when={wide()}
      fallback={
        <Column weight={1} gap={2} padding={[0, 8, 0, 0]}>
          <Text maxLines={2}>{row.of.message || row.of.sha.slice(0, 7)}</Text>
          <Text role="small" tone="muted" maxLines={1}>
            {[row.of.sha.slice(0, 7), row.of.author].filter((x) => x).join(' · ')}
          </Text>
        </Column>
      }
    >
      <Row {...commit()} gap={12} align="center" padding={[0, 24, 0, 0]}>
        <Text weight={1} maxLines={1}>
          {row.of.message || row.of.sha.slice(0, 7)}
        </Text>
        <Row gap={4} align="center">
          <Text role="small" tone="muted" maxLines={1} visible={!!row.of.author}>
            {`${row.of.author},`}
          </Text>
          <Timestamp at={row.of.at} style="short" role="small" tone="muted" />
        </Row>
        <Text role="codeSmall" tone="muted">
          {row.of.sha.slice(0, 7)}
        </Text>
      </Row>
    </Show>
  )
  /** Beside the mark of what serves: which version it is, and since when. */
  const Serving = (of: { env: Env }) => (
    <Column gap={0}>
      <Text role="codeSmall" maxLines={1}>
        {`#${of.env.current?.number}`}
      </Text>
      <Timestamp at={of.env.current?.finishedAt ?? null} style="short" role="small" tone="muted" />
    </Column>
  )
  return (
    <Column gap={10} testTag={`board:${p().id}`}>
      <Row gap={8} align="center">
        <StatusDot hue={props.hue} />
        <Text role="heading" weight={1} maxLines={2}>
          {ready() ? readyTitle(ready() as Ready, list().value) : p().name}
        </Text>
      </Row>
      <Show when={envs().length} fallback={<Text tone="muted">It has no environment yet</Text>}>
        <Row gap={0} align="end">
          <Spacer size={wide() ? commit().width : undefined} weight={wide() ? undefined : 1} />
          <For each={cells()}>
            {(env) => (
              <Column width={cell()} align={wide() ? 'start' : 'center'}>
                <Show when={env}>
                  {(e) => (
                    <Column align={wide() ? 'start' : 'center'} gap={4} testTag={`column:${e().id}`}>
                      <Show when={wide()} fallback={<ShortTag env={e()} />}>
                        <EnvTag env={e()} onPress={() => openEnv(e())} />
                      </Show>
                      <Text role="codeSmall" tone="muted" maxLines={1} visible={!wide() || !e().current}>
                        {e().current ? `#${e().current?.number}` : 'nothing yet'}
                      </Text>
                    </Column>
                  )}
                </Show>
              </Column>
            )}
          </For>
        </Row>
        <Divider />
        <Show
          when={rows().length}
          fallback={
            <Show
              when={from() && !list().error && !list().value}
              fallback={<NoCommits project={p()} error={list().error} />}
            >
              <Spinner padding={8} />
            </Show>
          }
        >
          <Column gap={wide() ? 2 : 10}>
            <For each={rows()}>
              {(row) => (
                <Row gap={0} align="center" testTag={`commit:${row.commit.sha}`}>
                  <Commit of={row.commit} />
                  <For each={cells()}>
                    {(e) => {
                      const place = () => (e ? placeOf(list().value ?? [], row.i, e) : 'unknown')
                      return (
                        <Row width={cell()} gap={10} align="center" justify={wide() ? 'start' : 'center'}>
                          <Show when={LOOK[place()]}>
                            {(part) => (
                              <Block
                                testTag={`at:${row.commit.sha}:${e?.id}`}
                                part={part()}
                                label={`${e?.name} ${SAYS[place()]}`}
                              />
                            )}
                          </Show>
                          <Show when={wide() && place() === 'serves' && e}>{(env) => <Serving env={env()} />}</Show>
                        </Row>
                      )
                    }}
                  </For>
                </Row>
              )}
            </For>
          </Column>
          <Text role="small" tone="muted" visible={hidden() > 0}>{`And ${many(hidden(), 'commit')} more`}</Text>
        </Show>
        <Uneven
          project={p()}
          world={props.world}
          cells={cells()}
          commit={wide() ? (commit().width as number) : null}
          at={props.compared}
        />
      </Show>
      <Show when={!props.aside && ready()}>
        {(r) => (
          <>
            <Lacking ready={r()} world={props.world} at={props.compared} />
            <WayUp ready={r()} commits={list().value} world={props.world} testTag={`take:${p().id}`} told />
          </>
        )}
      </Show>
    </Column>
  )
}

/** A narrow column's name: production is filled there too, by its first letters. */
const ShortTag = (props: { env: Env }) => (
  <EnvTag
    env={{ ...props.env, name: props.env.production && /^production$/i.test(props.env.name) ? 'prod' : props.env.name }}
    onPress={() => openEnv(props.env)}
  />
)

/** The projects whose values somebody asked to compare. */
const [asked, setAsked] = createSignal<ReadonlySet<string>>(new Set())

/** The values and secrets that aren't the same in every environment, under the commits that aren't. */
function Uneven(props: {
  project: Project
  world: World
  cells: readonly (Env | null)[]
  /** How wide a commit is; null: no columns, and a name is said in words. */
  commit: number | null
  at?: boolean
}) {
  const id = () => props.project.id
  const envs = createMemo(() => props.cells.filter((e): e is Env => e !== null))
  const able = () => props.world.can(FN.values) && envs().length > 1
  const wanted = () => able() && (props.at || asked().has(id()))
  const kept = useReads<Values>(() => (wanted() ? envs().map(valuesAsk) : []))
  const of = (env: string) => kept().get(`values ${env}`)?.value
  const read = createMemo(() => unevenOf(envs(), of))
  const failed = createMemo(() => envs().filter((e) => kept().get(`values ${e.id}`)?.error))
  const reading = () =>
    !kept()
      .values()
      .every((k) => k.value || k.error)
  const [all, setAll] = createSignal(false)
  const odd = () => read()?.odd ?? []
  const shown = createMemo(() => (all() ? odd() : odd().slice(0, NAMES)))
  return (
    <Show when={able()}>
      <Show
        when={wanted()}
        fallback={
          <Row>
            <Button
              testTag={`compare:${id()}`}
              kind="ghost"
              small
              onPress={() => setAsked((s) => new Set(s).add(id()))}
            >
              Compare its values
            </Button>
          </Row>
        }
      >
        <Column gap={props.commit === null ? 8 : 6} testTag={`values:${id()}`}>
          <For each={shown()}>
            {(u) => (
              <Show
                when={props.commit}
                fallback={
                  <Row gap={8} align="start" testTag={`value:${u.name}`}>
                    <Icon name={u.variable ? 'sliders-horizontal' : 'key-round'} size={14} tone="muted" />
                    <Column weight={1} gap={2}>
                      <Text role="codeSmall" maxLines={1} overflow="middle">
                        {u.name}
                      </Text>
                      <Text role="small" tone={lacks(u) ? 'attention' : 'muted'} maxLines={3}>
                        {inWords(u, envs())}
                      </Text>
                    </Column>
                  </Row>
                }
              >
                {(width) => (
                  <Row gap={0} align="center" testTag={`value:${u.name}`}>
                    <Row width={width()} gap={8} align="center" padding={[0, 24, 0, 0]}>
                      <Icon name={u.variable ? 'sliders-horizontal' : 'key-round'} size={14} tone="muted" />
                      <Text role="codeSmall" tone="muted" weight={1} maxLines={1} overflow="middle">
                        {u.name}
                      </Text>
                    </Row>
                    <For each={props.cells}>
                      {(e) => (
                        <Column width={CELL} padding={[0, 12, 0, 0]}>
                          <Text
                            role="codeSmall"
                            maxLines={1}
                            overflow="middle"
                            tone={TONES[(e && u.cells.get(e.id)?.had) || 'absent']}
                          >
                            {(e && u.cells.get(e.id)?.text) ?? ''}
                          </Text>
                        </Column>
                      )}
                    </For>
                  </Row>
                )}
              </Show>
            )}
          </For>
          <Show when={!all() && odd().length > NAMES}>
            <Row>
              <Button testTag={`all-values:${id()}`} kind="ghost" small onPress={() => setAll(true)}>
                {`${odd().length - NAMES} more aren’t the same`}
              </Button>
            </Row>
          </Show>
          <Text role="small" tone="muted" maxLines={2} testTag={`even:${id()}`} visible={!reading()}>
            {[
              read()?.same
                ? `${many(read()?.same ?? 0, 'value')} ${read()?.same === 1 ? 'is' : 'are'} the same everywhere.`
                : '',
              failed().length ? `Couldn’t read the values of ${and(failed().map((e) => e.name))}.` : '',
            ]
              .filter((x) => x)
              .join(' ')}
          </Text>
          <Spinner padding={4} visible={reading()} />
        </Column>
      </Show>
    </Show>
  )
}
const TONES: Record<Had, Tone> = { set: 'secondary', unset: 'attention', unread: 'faint', absent: 'faint' }
const lacks = (u: Odd): boolean => [...u.cells.values()].some((c) => c.had === 'unset')

/** What the commits that wait need and don't find where they go: said before the way up, for it stops them there. */
function Lacking(props: { ready: Ready; world: World; at?: boolean }) {
  const wanted = () => props.world.can(FN.values) && (props.at || asked().has(props.ready.project.id))
  const from = useRead<Values>(() => (wanted() ? valuesAsk(props.ready.from) : null))
  const to = useRead<Values>(() => (wanted() ? valuesAsk(props.ready.to) : null))
  const names = createMemo(() => lackingFor(from().value, to().value))
  return (
    <Show when={names().length}>
      <Column gap={8} testTag={`lacking:${props.ready.project.id}`}>
        <For each={names().slice(0, NAMES)}>
          {(n) => (
            <Row gap={8} align="start">
              <Icon name="key-round" size={16} tone="attention" />
              <Column weight={1} gap={2}>
                <Text role="code" maxLines={1} overflow="middle">
                  {n.name}
                </Text>
                <Text role="small" tone="attention" maxLines={3}>
                  {n.known
                    ? `${props.ready.to.name} has no value for it. The commits would wait there until it has`
                    : `${props.ready.to.name} doesn’t ask for it yet, and the commits do. See that it has a value`}
                </Text>
              </Column>
            </Row>
          )}
        </For>
        <Text role="small" tone="attention" visible={names().length > NAMES}>
          {`And ${names().length - NAMES} more`}
        </Text>
      </Column>
    </Show>
  )
}

/** Without the branch's commits, what serves is all that can be said. */
function NoCommits(props: { project: Project; error: Error | null }) {
  return (
    <Column gap={6} testTag={`no-commits:${props.project.id}`}>
      <Text role="small" tone="muted">
        {props.error
          ? `Couldn’t read its commits: ${why(props.error)}`
          : props.project.repository
            ? 'Its branch has no commit yet'
            : 'It has no repository: its code is sent to it'}
      </Text>
      <For each={inOrder(props.project.envs).filter((e) => e.current)}>
        {(e) => (
          <Text role="small" maxLines={2}>
            {`${e.name}: ${e.current ? titleOf(e.current) : ''}`}
          </Text>
        )}
      </For>
    </Column>
  )
}

const titled = (e: Env): string => (e.current ? titleOf(e.current) : 'Nothing live yet')

/** One name (production, staging) across the projects: what each runs there. */
function OneName(props: { name: string; world: World; hue: (id: string) => Hue }) {
  const envs = () => props.world.envs().filter((e) => e.name === props.name)
  return (
    <Column gap={10} testTag={`name:${props.name}`}>
      <Row>
        <Show when={envs()[0]}>{(e) => <EnvTag env={e()} />}</Show>
      </Row>
      <Each of={envs()} id={(e) => e.id} first={10}>
        {(e) => (
          <Row gap={10} align="center">
            <StateMark state={props.world.state(e())} />
            <Column weight={1} gap={2}>
              <Text role="strong" maxLines={1} onPress={() => openEnv(e())} testTag={`where:${e().id}`}>
                {e().project}
              </Text>
              <Text role="small" tone="muted" maxLines={1}>
                {titled(e())}
              </Text>
            </Column>
            <Show when={isGoing(e().latest) && e().latest}>
              {(d) => <ReleaseTag number={d().number} state="coming" />}
            </Show>
            <Show when={e().current}>{(d) => <ReleaseTag number={d().number} state="live" />}</Show>
          </Row>
        )}
      </Each>
    </Column>
  )
}
