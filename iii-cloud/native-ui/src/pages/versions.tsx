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
} from '@iii-dev/native-ui'
import { openUrl, pullRequest } from '../actions'
import type { Commit, Env, Project } from '../model/api'
import { aheadOf, between, inOrder, type Place, placeOf, type Ready } from '../model/versions'
import { many, titleOf, why } from '../model/words'
import { commitsAsk, useRead, useWorld, type World } from '../store'
import { Gate } from '../ui/gate'
import { openEnv, readyTitle } from '../ui/need'
import { EnvTag, huesOf, room, Silence, StateMark } from '../ui/parts'
import { Release, type ReleaseState, ReleaseTag } from '../ui/release'

const LOOK: Record<Place, ReleaseState | null> = {
  serves: 'live',
  has: 'past',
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
  return (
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
          fallback={<For each={names()}>{(name) => <OneName name={name} world={props.world} hue={hue()} />}</For>}
        >
          <For each={projects()}>{(p) => <Board project={p} hue={hue()(p.id)} world={props.world} />}</For>
        </Show>
      </Column>
    </Scroll>
  )
}

/** How many commits a project shows: what is waiting, what production runs, and a little before it. */
const SHOWN = 12

function Board(props: { project: Project; hue: Hue; world: World }) {
  const p = () => props.project
  const envs = createMemo(() => inOrder(p().envs))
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
          <For each={envs()}>
            {(e) => (
              <Column width={cell()} align="center" gap={4} testTag={`column:${e.id}`}>
                <Text role="small" tone={e.production ? 'default' : 'muted'} maxLines={1} onPress={() => openEnv(e)}>
                  {room() === 'phone' && e.production ? 'prod' : e.name}
                </Text>
                <Text role="codeSmall" tone="muted" maxLines={1}>
                  {e.current ? `#${e.current.number}` : 'none'}
                </Text>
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
                <For each={envs()}>
                  {(e) => {
                    const place = () => placeOf(list().value ?? [], row.i, e)
                    return (
                      <Column width={cell()} align="center">
                        <Show when={LOOK[place()]}>
                          {(state) => (
                            <Release
                              testTag={`at:${row.commit.sha}:${e.id}`}
                              state={state()}
                              hue={props.hue}
                              size={24}
                              label={`${e.name} ${SAYS[place()]}`}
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
      <Show when={ready() && pullRequest(ready() as Ready)}>
        {(url: Accessor<string>) => (
          <Column gap={6}>
            <Row>
              <Button
                testTag={`take:${p().id}`}
                kind="primary"
                trailingIcon="arrow-up-right"
                onPress={() => openUrl(url())}
              >
                {`Open the pull request to ${ready()?.to.name}`}
              </Button>
            </Row>
            <Text role="small" tone="muted">
              GitHub opens it with every commit of the branch. Nothing goes live until it is merged.
            </Text>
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

/** One name (production, staging) across the projects: what each runs there. */
function OneName(props: { name: string; world: World; hue: (id: string) => Hue }) {
  const envs = () => props.world.envs().filter((e) => e.name === props.name)
  return (
    <Column gap={10} testTag={`name:${props.name}`}>
      <Row>
        <Show when={envs()[0]}>{(e) => <EnvTag env={e()} />}</Show>
      </Row>
      <For each={envs()}>
        {(e) => (
          <Row gap={10} align="center">
            <StateMark state={props.world.state(e)} />
            <Column weight={1} gap={2}>
              <Text role="strong" maxLines={1} onPress={() => openEnv(e)} testTag={`where:${e.id}`}>
                {e.project}
              </Text>
              <Text role="small" tone="muted" maxLines={1}>
                {e.current ? titleOf(e.current) : 'Nothing live yet'}
              </Text>
            </Column>
            <Show when={e.latest && ['queued', 'in_progress'].includes(e.latest.status) && e.latest}>
              {(d) => <ReleaseTag number={d().number} state="coming" hue={props.hue(e.projectId)} />}
            </Show>
            <Show when={e.current}>
              {(d) => <ReleaseTag number={d().number} state="live" hue={props.hue(e.projectId)} />}
            </Show>
          </Row>
        )}
      </For>
    </Column>
  )
}
