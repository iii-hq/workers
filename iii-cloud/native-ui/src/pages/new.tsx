/**
 * A project put online: one sentence in place of a form, the words a person
 * chooses with a line under them, and under it the project as it takes shape.
 * Making it runs nothing; what goes online is held, with what it needs given
 * first.
 */

import {
  Button,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  iii,
  type JSX,
  ListRow,
  Page,
  Row,
  Scroll,
  Sentence,
  Show,
  Spinner,
  Switch,
  Text,
  TextField,
  untrack,
  usePage,
} from '@iii-dev/native-ui'
import { copy, isBusy, makeProject, newKey, startChat } from '../actions'
import {
  type ComposeFile,
  choices,
  ENVS,
  envWrong,
  firstReady,
  frameOfFile,
  type Repo,
  repoLine,
  type Slot,
  type Standing,
  sentenceOf,
  shortOf,
  standingOf,
} from '../model/begin'
import { inOrder } from '../model/versions'
import { and, many, why } from '../model/words'
import { again, FN, reposAsk, useReads, useWorld, type World } from '../store'
import { mayBegin, teamsOf } from '../ui/begin'
import { FirstFoot, FirstView, useFirst } from '../ui/first'
import { column, FrameView } from '../ui/frame'
import { Gate } from '../ui/gate'
import { Each, room, Small } from '../ui/parts'

export function NewPage() {
  const world = useWorld()
  return (
    <Page testTag="new" title="New project">
      <Gate world={world} empty>
        <Show
          when={mayBegin(world)}
          fallback={
            <EmptyState
              testTag="new-not-you"
              icon="lock"
              title="Not with your role"
              description={
                world.can(FN.write)
                  ? 'Only an owner or an admin of the team puts a new project online. Ask one of them.'
                  : 'The iii-cloud worker on this computer is too old for it.'
              }
            />
          }
        >
          <Begin world={world} />
        </Show>
      </Gate>
    </Page>
  )
}

/** Every repository in reach fits in the page up to here; past it a name is typed. */
const MANY = 8

function Begin(props: { world: World }) {
  const w = props.world
  const teams = createMemo(() => teamsOf(w))
  const reads = useReads<readonly Repo[]>(() => teams().map((t) => reposAsk(t.id)))
  const repos = createMemo(() =>
    reads()
      .values()
      .flatMap((k) => k.value ?? []),
  )
  const settled = () =>
    reads()
      .values()
      .every((k) => k.value || k.error)
  const failed = () =>
    reads()
      .values()
      .find((k) => k.error)?.error ?? null

  const [chosen, setChosen] = createSignal<number | null>(null)
  const [path, setPath] = createSignal<string | null>(null)
  const [named, setNamed] = createSignal<string | null>(null)
  const [users, setUsers] = createSignal<boolean | null>(null)
  const [slot, setSlot] = createSignal<Slot | null>(null)
  const [made, setMade] = createSignal<{ env: string; repo: Repo; file: ComposeFile; name: string } | null>(null)

  // The newest that can go online is what most came for, and stays: a later reading never changes the choice.
  createEffect(() => {
    if (chosen() !== null || !settled() || !repos().length) return
    const first = firstReady(repos(), untrack(w.projects))
    if (first) setChosen(first.id)
  })
  const repo = createMemo(() => made()?.repo ?? repos().find((r) => r.id === chosen()) ?? null)
  const standing = createMemo((): Standing | null => {
    const r = repo()
    return r ? standingOf(r, w.projects()) : null
  })
  const file = createMemo((): ComposeFile | null => {
    const r = repo()
    const all = r ? choices(r) : []
    return made()?.file ?? all.find((f) => f.path === path()) ?? all[0] ?? null
  })
  const env = () => made()?.name ?? named() ?? file()?.env ?? 'production'
  const production = () => users() ?? env() === 'production'
  const can = () => standing()?.kind === 'ready' && !made()

  const make = async () => {
    const [r, f] = [repo(), file()]
    if (!r || !f || envWrong(env())) return
    const name = env()
    const answer = await makeProject({
      teamId: r.teamId,
      repositoryId: r.id,
      repository: r.name,
      file: f.path,
      env: name,
      production: production(),
    })
    if (!answer) return
    setSlot(null)
    setMade({ env: answer.env, repo: r, file: f, name })
  }
  /** Without one there is nothing else to look at. */
  const choosing = () => slot() === 'repo' || !repo()
  const pick = (id: Slot) => setSlot((on) => (on === id ? null : id))

  const Choose = () => (
    <>
      <Show when={choosing()}>
        <Repos
          all={repos()}
          teams={teams().length > 1 ? new Map(teams().map((t) => [t.id, t.name])) : null}
          world={w}
          chosen={chosen()}
          onChoose={(r) => {
            setChosen(r.id)
            setPath(null)
            setNamed(null)
            setUsers(null)
            setSlot(null)
          }}
        />
      </Show>
      <Show when={slot() === 'file' && repo()}>
        {(r) => (
          <Column testTag="files">
            <For each={choices(r())}>
              {(f) => (
                <ListRow
                  testTag={`file:${f.path}`}
                  title={f.path}
                  subtitle={many(f.workers.length, 'worker')}
                  selected={file()?.path === f.path}
                  onPress={() => {
                    setPath(f.path)
                    setSlot(null)
                  }}
                />
              )}
            </For>
          </Column>
        )}
      </Show>
      <Show when={slot() === 'env'}>
        <EnvName
          name={env()}
          production={production()}
          onName={(name) => {
            setNamed(name)
            setUsers(null)
          }}
          onProduction={setUsers}
        />
      </Show>
    </>
  )

  return (
    <Show
      when={repos().length || made()}
      fallback={
        <Show when={settled()} fallback={<Spinner testTag="loading" padding={32} />}>
          <EmptyState
            testTag="no-repo"
            icon="git-branch"
            title={failed() ? 'Couldn’t read the repositories' : 'No repository yet'}
            description={
              failed()
                ? why(failed())
                : `A repository shows here once ${and(teams().map((t) => t.name))} gives iii cloud access to it on GitHub.`
            }
            actions={
              <Button
                testTag="look-again"
                kind="outline"
                enabled={iii.env.online}
                onPress={() => again((k) => k.startsWith('repos'))}
              >
                Look again
              </Button>
            }
          />
        </Show>
      }
    >
      <Show
        when={made()}
        fallback={
          <Frame
            footed={can()}
            foot={
              <Show when={can() && repo()}>
                {(r) => (
                  <Column gap={8} weight={1}>
                    <Row>
                      <Button
                        testTag="make"
                        weight={room() === 'phone' ? 1 : undefined}
                        kind="primary"
                        enabled={!envWrong(env()) && iii.env.online}
                        loading={isBusy(newKey({ repositoryId: r().id }))}
                        onPress={() => void make()}
                      >
                        {`Create ${shortOf(r().name)}`}
                      </Button>
                    </Row>
                    <Small testTag="make-then">
                      {`Nothing runs yet. From here on, a push to ${r().branch} goes online.`}
                    </Small>
                  </Column>
                )}
              </Show>
            }
          >
            <Say parts={sentenceOf(repo(), file(), env())} slot={choosing() ? 'repo' : slot()} onSlot={pick} />
            <Choose />
            <Show when={!choosing()}>
              <Show when={standing()?.kind === 'ready' && file()}>
                {(f) => <FrameView of={frameOfFile(f())} up={new Set()} />}
              </Show>
              <Show when={repo() && standing()?.kind !== 'ready' && standing()}>
                {(s) => <NotReady standing={s()} />}
              </Show>
            </Show>
          </Frame>
        }
      >
        {(m) => (
          <Show when={w.env(m().env)} fallback={<Spinner testTag="making" padding={32} />}>
            {(_e) => <Made world={w} id={m().env} parts={sentenceOf(m().repo, m().file, m().name, true)} />}
          </Show>
        )}
      </Show>
    </Show>
  )
}

const Say = (props: { parts: ReturnType<typeof sentenceOf>; slot?: Slot | null; onSlot?: (slot: Slot) => void }) => (
  <Sentence
    testTag="sentence"
    role="display"
    parts={props.parts}
    active={props.slot ?? undefined}
    onSelect={(id) => props.onSlot?.(id as Slot)}
  />
)

/** What is read, and the one thing to do: always in reach under it on a phone, right after it in the middle of a wider page. */
function Frame(props: { children: JSX.Element; foot: JSX.Element; footed: boolean }) {
  return (
    <Show
      when={room() === 'phone'}
      fallback={
        <Scroll weight={1}>
          <Column align="center" padding={[40, 32]}>
            <Column gap={32} width={column()}>
              {props.children}
              <Row visible={props.footed} testTag="foot">
                {props.foot}
              </Row>
            </Column>
          </Column>
        </Scroll>
      }
    >
      <Column weight={1}>
        <Scroll weight={1}>
          <Column gap={24} padding={[16, 16, 24, 16]}>
            {props.children}
          </Column>
        </Scroll>
        <Show when={props.footed}>
          <Divider />
          <Row padding={[12, 16]} testTag="foot">
            {props.foot}
          </Row>
        </Show>
      </Column>
    </Show>
  )
}

/** From here on it is a project: its parts, what it waits for, and the hold. */
function Made(props: { world: World; id: string; parts: ReturnType<typeof sentenceOf> }) {
  const me = usePage()
  const env = createMemo((had?: ReturnType<World['env']>) => props.world.env(props.id) ?? had)
  const first = useFirst(props.world, () => env() as NonNullable<ReturnType<World['env']>>)
  const online = () => !!env()?.current
  const see = () => void iii.nav.replace(me, 'env', { id: props.id })
  return (
    <Frame
      footed
      foot={
        <Show when={online()} fallback={<FirstFoot of={first} />}>
          <Button testTag="see-project" kind="primary" weight={room() === 'phone' ? 1 : undefined} onPress={see}>
            See its page
          </Button>
        </Show>
      }
    >
      <Show when={online()} fallback={<Say parts={props.parts} />}>
        <Text role="display" testTag="online">
          {`${env()?.project} is online`}
        </Text>
        <Show when={env()?.url}>
          {(url) => (
            <ListRow
              testTag="address"
              title={url().replace(/^https?:\/\//, '')}
              subtitle="Its address. Press to copy it."
              icon="globe"
              onPress={() => void copy(url())}
            />
          )}
        </Show>
      </Show>
      <FirstView of={first} />
    </Frame>
  )
}

function Repos(props: {
  all: readonly Repo[]
  /** The names of the teams, where there is more than one. */
  teams: ReadonlyMap<string, string> | null
  world: World
  chosen: number | null
  onChoose: (r: Repo) => void
}) {
  const [typed, setTyped] = createSignal('')
  const found = createMemo(() => {
    const text = typed().trim().toLowerCase()
    return text ? props.all.filter((r) => r.name.toLowerCase().includes(text)) : props.all
  })
  return (
    <Column gap={8} testTag="repos">
      <Show when={props.all.length > MANY}>
        <TextField
          testTag="find-repo"
          leadingIcon="search"
          placeholder={`One of ${props.all.length} repositories`}
          autocorrect={false}
          value={typed()}
          onChange={setTyped}
        />
      </Show>
      <Column>
        <Each of={found()} id={(r) => `${r.teamId} ${r.id}`} first={MANY}>
          {(r) => (
            <ListRow
              testTag={`repo:${r().name}`}
              title={r().name}
              subtitle={[repoLine(r(), standingOf(r(), props.world.projects())), props.teams?.get(r().teamId)]
                .filter((x) => x)
                .join(' · ')}
              selected={props.chosen === r().id}
              onPress={() => props.onChoose(r())}
            />
          )}
        </Each>
      </Column>
      <Small testTag="none-found" visible={found().length === 0}>
        {`No repository here is called “${typed().trim()}”.`}
      </Small>
    </Column>
  )
}

function EnvName(props: {
  name: string
  production: boolean
  onName: (name: string) => void
  onProduction: (is: boolean) => void
}) {
  const [other, setOther] = createSignal(!ENVS.some((e) => e === props.name))
  return (
    <Column gap={12} testTag="env-name">
      <Row gap={8} wrap>
        <For each={ENVS}>
          {(name) => (
            <Chip
              testTag={`name:${name}`}
              text={name}
              selected={!other() && props.name === name}
              onPress={() => {
                setOther(false)
                props.onName(name)
              }}
            />
          )}
        </For>
        <Chip
          testTag="name:other"
          text="Another name"
          selected={other()}
          onPress={() => {
            setOther(true)
            props.onName('')
          }}
        />
      </Row>
      <Show when={other()}>
        <TextField
          testTag="name"
          a11yLabel="The name of its first environment"
          placeholder="Its name"
          autocorrect={false}
          mono
          value={props.name}
          onChange={props.onName}
        />
        <Small tone={props.name && envWrong(props.name) ? 'warning' : 'muted'}>{envWrong(props.name) ?? ''}</Small>
      </Show>
      <Switch
        testTag="production"
        label="It is production: people use it"
        checked={props.production}
        onChange={props.onProduction}
      />
    </Column>
  )
}

/** What stands in its way, and what can be done about it: an agent prepares it, in a chat the person sends. */
function NotReady(props: { standing: Standing }) {
  const me = usePage()
  const [none, setNone] = createSignal(false)
  const not = () => (props.standing.kind === 'not' ? props.standing : null)
  const here = () => (props.standing.kind === 'here' ? props.standing.project : null)
  return (
    <Column gap={12} testTag="not-ready">
      <Show when={here()}>
        {(p) => (
          <>
            <Text role="heading">{`${p().name} is already here`}</Text>
            <Text tone="secondary">
              {p().envs.length ? `It has ${and(inOrder(p().envs).map((e) => e.name))}.` : 'It has no environment yet.'}
            </Text>
            <Show when={inOrder(p().envs)[0]}>
              {(e) => (
                <Row>
                  <Button
                    testTag="see-here"
                    kind="primary"
                    onPress={() => void iii.nav.replace(me, 'env', { id: e().id })}
                  >
                    {`See ${p().name}`}
                  </Button>
                </Row>
              )}
            </Show>
          </>
        )}
      </Show>
      <Show when={not()}>
        {(s) => (
          <>
            <Text role="heading">{s().title}</Text>
            <Text tone="secondary">{s().text}</Text>
            <Show when={s().ask}>
              {(ask) => (
                <Show
                  when={!none()}
                  fallback={
                    <Text testTag="no-agent">
                      This iii has no agent to ask. Set one up in the app’s Chat, then ask it again.
                    </Text>
                  }
                >
                  <Row>
                    <Button
                      testTag="prepare"
                      kind="primary"
                      onPress={() => void startChat(ask()).then((ok) => setNone(!ok))}
                    >
                      Let an agent prepare it
                    </Button>
                  </Row>
                  <Small>A chat opens with it written, for you to send. You read the change before it is merged.</Small>
                </Show>
              )}
            </Show>
          </>
        )}
      </Show>
    </Column>
  )
}
