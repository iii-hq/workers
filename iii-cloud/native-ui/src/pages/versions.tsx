/** What is where: every commit of a project across its environments, or every project in one environment. */

import {
  type Accessor,
  Button,
  Column,
  createMemo,
  createSignal,
  Divider,
  For,
  type Hue,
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
} from '@iii-dev/native-ui'
import { openUrl, pullRequest } from '../actions'
import type { Commit, Env, Project } from '../model/api'
import { aheadOf, between, inOrder, isGoing, type Place, placeOf, type Ready, skipped } from '../model/versions'
import { many, titleOf, why } from '../model/words'
import { commitsAsk, useRead, useReads, useWorld, type World } from '../store'
import { Gate } from '../ui/gate'
import { openEnv, readyTitle } from '../ui/need'
import { Each, EnvTag, Heading, huesOf, room, Silence, StateMark } from '../ui/parts'
import { Block, type ReleaseState, ReleaseTag } from '../ui/release'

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
          <Take project={p()} projects={projects()} />
        </Row>
      )}
    </Show>
  )
}

/** On a desk, beside the board: what would go up, and what else isn't the same everywhere. */
function Take(props: { project: Project; projects: readonly Project[] }) {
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
    <Column width={348} testTag="take">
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
        {(url) => (
          <>
            <Divider />
            <Column gap={6} padding={16}>
              <PullButton project={props.project} to={ready().to.name} url={url()} wide />
            </Column>
          </>
        )}
      </Show>
    </Column>
  )
}

function PullButton(props: { project: Project; to: string; url: string; wide?: boolean }) {
  return (
    <>
      <Row>
        <Button
          testTag={`take:${props.project.id}`}
          kind="primary"
          weight={props.wide ? 1 : undefined}
          trailingIcon="arrow-up-right"
          onPress={() => openUrl(props.url)}
        >
          {`Open the pull request to ${props.to}`}
        </Button>
      </Row>
      <Text role="small" tone="muted">
        GitHub opens it with every commit of the branch. Nothing goes live until it is merged.
      </Text>
    </>
  )
}

/** How many commits a project shows: what is waiting, what production runs, and a little before it. */
const SHOWN = 12

function Board(props: {
  project: Project
  hue: Hue
  world: World
  /** The names of the columns; null: the project's own. */
  columns?: readonly string[] | null
  /** Whether the way up is said beside the board, and not under it. */
  aside?: boolean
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
  const cell = () => (room() === 'phone' ? 58 : 108)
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
          <Spacer weight={1} />
          <For each={cells()}>
            {(env) => (
              <Column width={cell()} align="center" gap={4}>
                <Show when={env}>
                  {(e) => (
                    <Column align="center" gap={4} testTag={`column:${e().id}`}>
                      <Text
                        role="small"
                        tone={e().production ? 'default' : 'muted'}
                        maxLines={1}
                        onPress={() => openEnv(e())}
                      >
                        {room() === 'phone' && e().production ? 'prod' : e().name}
                      </Text>
                      <Text role="codeSmall" tone="muted" maxLines={1}>
                        {e().current ? `#${e().current?.number}` : 'none'}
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
          <For each={rows()}>
            {(row) => (
              <Row gap={0} align="center" testTag={`commit:${row.commit.sha}`}>
                <Column weight={1} gap={2} padding={[0, 8, 0, 0]}>
                  <Text maxLines={room() === 'phone' ? 2 : 1}>{row.commit.message || row.commit.sha.slice(0, 7)}</Text>
                  <Text role="small" tone="muted" maxLines={1}>
                    {[row.commit.sha.slice(0, 7), row.commit.author].filter((x) => x).join(' · ')}
                  </Text>
                </Column>
                <For each={cells()}>
                  {(e) => {
                    const place = () => (e ? placeOf(list().value ?? [], row.i, e) : 'unknown')
                    return (
                      <Column width={cell()} align="center">
                        <Show when={LOOK[place()]}>
                          {(part) => (
                            <Block
                              testTag={`at:${row.commit.sha}:${e?.id}`}
                              part={part()}
                              hue={props.hue}
                              label={`${e?.name} ${SAYS[place()]}`}
                            />
                          )}
                        </Show>
                      </Column>
                    )
                  }}
                </For>
              </Row>
            )}
          </For>
          <Text role="small" tone="muted" visible={hidden() > 0}>{`And ${many(hidden(), 'commit')} more`}</Text>
        </Show>
      </Show>
      <Show when={ready() && !props.aside && pullRequest(ready() as Ready)}>
        {(url: Accessor<string>) => (
          <Column gap={6}>
            <PullButton project={p()} to={ready()?.to.name ?? ''} url={url()} />
          </Column>
        )}
      </Show>
    </Column>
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
              {(d) => <ReleaseTag number={d().number} state="coming" hue={props.hue(e().projectId)} />}
            </Show>
            <Show when={e().current}>
              {(d) => <ReleaseTag number={d().number} state="live" hue={props.hue(e().projectId)} />}
            </Show>
          </Row>
        )}
      </Each>
    </Column>
  )
}
