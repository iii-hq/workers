/** Who changed what in a project, and what came after: iii cloud's record beside what broke. */

import {
  type Accessor,
  Avatar,
  Button,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  type Hue,
  IconButton,
  iii,
  type JsonObject,
  ListRow,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusDot,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { type Bars, type Deployment, type Env, obj, type Project, readActivity, str } from '../model/api'
import { isCounted, lastHours, startOf } from '../model/day'
import type { Known } from '../model/needs'
import { type Event, headOf, KEYS, only, peopleOf, type Read, sinceOf, threadOf, withPage } from '../model/thread'
import { marksIn } from '../model/versions'
import { DAY, MINUTE, many, why } from '../model/words'
import {
  type Ask,
  again,
  cloud,
  deploymentsAsk,
  now,
  trafficAsk,
  useRead,
  useReads,
  useWorld,
  type World,
  weekAsk,
} from '../store'
import { Axis, DayBars, Marks } from '../ui/clock'
import { Gate } from '../ui/gate'
import { BackButton, openEnv } from '../ui/need'
import { Dated, Deed, Deeds, Each, Heading, huesOf, low, room, Silence, Small, share } from '../ui/parts'
import { EventRow } from '../ui/thread'

const pageOf = async (p: Project, cursor: string | null): Promise<Read> => {
  const raw = await cloud(`/teams/${p.teamId}/projects/${p.id}/activity`, cursor ? { cursor } : {})
  return { acts: readActivity(raw), next: str(obj(raw)?.next_cursor) }
}
const newestAsk = (p: Project): Ask<Read> => ({ key: `record ${p.id}`, every: MINUTE, run: () => pageOf(p, null) })

export function ActivityPage(props: { params: JsonObject }) {
  const world = useWorld()
  const [id, setId] = createSignal(String(props.params.project ?? ''))
  const hue = createMemo(() => huesOf(world.projects()))
  // Without one asked for it begins with the one that fails, and stays there.
  createEffect(() => {
    const all = world.projects()
    if (id() || !all.length) return
    setId((all.find((p) => p.envs.some((e) => world.state(e) === 'failing')) ?? all[0]).id)
  })
  const project = createMemo(() => world.projects().find((p) => p.id === id()) ?? null)
  let switcher: NodeRef | null = null
  const change = async () => {
    const all = world.projects()
    const i = await iii.ui.actionMenu(switcher, { actions: all.map((p) => ({ label: p.name })) })
    if (all[i]) setId(all[i].id)
  }
  const many_ = () => world.projects().length > 1
  return (
    <Page
      testTag="activity"
      title={project()?.name ?? 'iii cloud'}
      actions={
        <Show when={many_() && room() !== 'desk'}>
          <IconButton
            testTag="switch"
            icon="chevrons-up-down"
            label="Another project"
            ref={(node) => {
              switcher = node
            }}
            onPress={() => void change()}
          />
        </Show>
      }
      top={<Silence world={world} />}
    >
      <Gate world={world}>
        <Row weight={1} align="stretch">
          <Show when={room() === 'desk' && many_()}>
            <Scroll width={248} testTag="projects">
              <Column padding={[16, 8]}>
                <Each of={world.projects()} id={(p) => p.id} first={12} step={6}>
                  {(p) => (
                    <ListRow
                      testTag={`project:${p().id}`}
                      title={p().name}
                      leading={<StatusDot hue={hue()(p().id)} />}
                      selected={project()?.id === p().id}
                      onPress={() => setId(p().id)}
                    />
                  )}
                </Each>
              </Column>
            </Scroll>
            <Divider vertical />
          </Show>
          <Column weight={1}>
            <Show
              when={project()?.id}
              keyed
              fallback={
                <EmptyState
                  testTag="gone"
                  icon="box"
                  title="It isn’t here any more"
                  description="This project was deleted, or you can’t open it."
                />
              }
            >
              {(_id: string) => (
                <Show when={project()}>
                  {(p: Accessor<Project>) => <Thread world={world} project={p} hue={() => hue()(p().id)} />}
                </Show>
              )}
            </Show>
          </Column>
        </Row>
      </Gate>
    </Page>
  )
}

function Thread(props: { world: World; project: Accessor<Project>; hue: Accessor<Hue> }) {
  const p = props.project
  const envs = () => p().envs
  const newest = useRead<Read>(() => newestAsk(p()))
  const [read, setRead] = createSignal<Read | null>(null)
  createEffect(() => {
    const page = newest().value
    if (page) setRead((had) => withPage(had, page, false))
  })
  const [older, setOlder] = createSignal<{ busy: boolean; error: unknown }>({ busy: false, error: null })
  const more = async () => {
    const cursor = read()?.next
    if (!cursor || older().busy) return
    setOlder({ busy: true, error: null })
    try {
      const page = await pageOf(p(), cursor)
      setRead((had) => withPage(had, page, true))
      setOlder({ busy: false, error: null })
    } catch (error) {
      setOlder({ busy: false, error })
    }
  }
  const lists = useReads<readonly Deployment[]>(() => envs().map(deploymentsAsk))
  const days = useReads<Bars>(() => envs().map((e) => trafficAsk(e)))
  const day = (id: string): Bars | null => days().get(`traffic ${id}`)?.value ?? null
  const known = (id: string): Known => ({
    bars: day(id),
    vitals: props.world.known(id).vitals,
    deployments: lists().get(`deployments ${id}`)?.value,
  })
  const all = createMemo<readonly Event[]>(() => {
    const r = read()
    return r ? threadOf({ envs: envs(), acts: r.acts, since: sinceOf(r), known, state: props.world.state }) : []
  })
  /** Those with a change older than a day: what came after it is in the week's own reading. */
  const long = createMemo(() => {
    const ids = new Set(
      all().flatMap((e) => (e.env && e.at !== null && now() - e.at > DAY - 60 * MINUTE ? [e.env] : [])),
    )
    return envs().filter((e) => ids.has(e.id))
  })
  const weeks = useReads<Bars>(() => long().map(weekAsk))
  const [who, setWho] = createSignal<string | null>(null)
  const people = createMemo(() => peopleOf(all()))
  const shown = createMemo(() => only(all(), people().some((x) => x.id === who()) ? who() : null))
  const minute = createMemo(() => Math.floor(now() / MINUTE) * MINUTE)
  const isOld = (e: Event) => e.at !== null && minute() - e.at >= DAY
  const head = createMemo(() => headOf(all(), envs(), props.world.state, minute()))
  const env = (id: string | null) => envs().find((e) => e.id === id)
  const phone = () => room() === 'phone'
  const pick = (id: string) => setWho((x) => (x === id ? null : id))
  const Rows = (part: { of: readonly Event[]; dated: boolean }) => (
    <Each of={part.of} id={(e) => e.id} first={6} step={3}>
      {(e) => (
        <EventRow
          e={e()}
          all={all()}
          env={env(e().env)}
          hue={props.hue()}
          now={minute()}
          day={e().env ? day(e().env as string) : null}
          week={weeks().get(`traffic7d ${e().env}`)?.value ?? null}
          dated={part.dated}
          last={e().id === shown()[shown().length - 1]?.id && !read()?.next}
          tagged={envs().length > 1}
        />
      )}
    </Each>
  )
  const Actions = (at: { e: Event; env: Env; tall?: boolean }) => (
    <Deeds>
      <Deed>
        <Button testTag="closer" kind="outline" weight={share()} onPress={() => openEnv(at.env, at.e.at)}>
          Look closer
        </Button>
      </Deed>
      <BackButton env={at.env} deployments={known(at.env.id).deployments} fill />
    </Deeds>
  )
  const trouble = createMemo(() => {
    const e = head().trouble
    const of = e && env(e.env)
    return of ? { e, env: of } : null
  })
  return (
    <Show
      when={read()}
      fallback={
        <Show
          when={newest().error}
          fallback={
            <Column weight={1} padding={32} align="center">
              <Spinner />
            </Column>
          }
        >
          {(e) => (
            <EmptyState
              testTag="record-failed"
              icon="history"
              title="Couldn’t read who changed what"
              description={`${why(e())}.`}
              actions={
                <Button testTag="retry" small onPress={() => again((k) => k === `record ${p().id}`)}>
                  Try again
                </Button>
              }
            />
          )}
        </Show>
      }
    >
      <Row weight={1} align="stretch">
        <Column weight={1}>
          <Scroll weight={1} testTag="thread">
            <Column gap={18} padding={phone() ? [12, 16, 24, 16] : [18, 24, 32, 24]}>
              <Column gap={6}>
                <Text role="title" size={phone() ? 28 : 26} maxLines={4} testTag="activity-title">
                  {head().title}
                </Text>
                <Small visible={!!head().text} testTag="activity-text">
                  {head().text ?? ''}
                </Small>
                <Show when={newest().error}>
                  {(e) => (
                    <Dated
                      testTag="record-old"
                      words={`Couldn’t read it again: ${why(e())}. This is from`}
                      at={newest().at}
                      style="relative"
                      tone="warning"
                      wrap
                    />
                  )}
                </Show>
              </Column>
              <Show when={low() && trouble()}>{(t) => <Actions e={t().e as Event} env={t().env} />}</Show>
              <Show when={people().length > 1 && room() !== 'desk'}>
                <Row gap={6} wrap testTag="people">
                  <Chip testTag="by:all" text="All" selected={who() === null} onPress={() => setWho(null)} />
                  <For each={people().map((x) => x.id)}>
                    {(id) => (
                      <Chip
                        testTag={`by:${id}`}
                        text={people().find((x) => x.id === id)?.name ?? ''}
                        selected={who() === id}
                        onPress={() => pick(id)}
                      />
                    )}
                  </For>
                </Row>
              </Show>
              <Show when={shown().some((e) => !isOld(e))}>
                <Column gap={12}>
                  <Heading title="THE LAST 24 HOURS" />
                  <Rows of={shown().filter((e) => !isOld(e))} dated={false} />
                </Column>
              </Show>
              <Show when={shown().some(isOld)}>
                <Column gap={12}>
                  <Heading title="BEFORE THAT" />
                  <Rows of={shown().filter(isOld)} dated />
                </Column>
              </Show>
              <Show
                when={read()?.next}
                fallback={
                  <Small testTag="the-end" visible={shown().length > 0}>
                    That is all iii cloud keeps of it.
                  </Small>
                }
              >
                <Row gap={12} align="center">
                  <Button
                    testTag="older"
                    kind="outline"
                    small
                    loading={older().busy}
                    enabled={iii.env.online}
                    onPress={() => void more()}
                  >
                    Show older
                  </Button>
                  <Small weight={1} tone="warning" visible={!!older().error} testTag="older-failed">
                    {`Couldn’t read them: ${why(older().error)}.`}
                  </Small>
                </Row>
              </Show>
            </Column>
          </Scroll>
          <Show when={room() !== 'desk' && !low() && trouble()}>
            {(t) => (
              <>
                <Divider />
                <Column padding={[10, 16]} testTag="foot">
                  <Actions e={t().e as Event} env={t().env} />
                </Column>
              </>
            )}
          </Show>
        </Column>
        <Show when={room() === 'desk'}>
          <Divider vertical />
          <Column width={376} testTag="beside">
            <Scroll weight={1}>
              <Column gap={24} padding={20}>
                <Show when={trouble()}>
                  {(t) => (
                    <Hours
                      e={t().e as Event}
                      env={t().env}
                      known={known(t().env.id)}
                      hue={props.hue()}
                      actions={Actions}
                    />
                  )}
                </Show>
                <Column gap={4} testTag="whose">
                  <Heading title="WHO CHANGED SOMETHING" />
                  <ListRow
                    testTag="whose:all"
                    title="Everybody"
                    trailing={
                      <Small>
                        {many(
                          people().reduce((n, x) => n + x.count, 0),
                          'change',
                        )}
                      </Small>
                    }
                    selected={who() === null}
                    onPress={() => setWho(null)}
                  />
                  <For each={people().map((x) => x.id)}>
                    {(id) => {
                      const one = () => people().find((x) => x.id === id)
                      return (
                        <ListRow
                          testTag={`whose:${id}`}
                          title={one()?.name ?? ''}
                          leading={
                            <Avatar name={one()?.name ?? ''} icon={id === KEYS ? 'key-round' : undefined} size={28} />
                          }
                          subtitle={many(one()?.count ?? 0, 'change')}
                          selected={who() === id}
                          trailing={<Timestamp at={one()?.last} style="relative" role="small" tone="muted" />}
                          onPress={() => pick(id)}
                        />
                      )
                    }}
                  </For>
                </Column>
              </Column>
            </Scroll>
          </Column>
        </Show>
      </Row>
    </Show>
  )
}

/** On a desk, beside the thread: the hours it broke in, with the versions of them, and what to do. */
function Hours(props: {
  e: Event
  env: Env
  known: Known
  hue: Hue
  actions: (at: { e: Event; env: Env }) => ReturnType<typeof Row>
}) {
  const bars = createMemo(() => lastHours(props.known.bars ?? props.env.bars, 6))
  const span = () => ({ from: bars().from, to: startOf(bars(), bars().requests.length) })
  const marks = createMemo(() => marksIn(props.known.deployments ?? [], span(), span().to))
  const Actions = props.actions
  return (
    <Column gap={12} testTag="hours">
      <Heading title={`${props.env.project} ${props.env.name}`.toUpperCase()} aside="the last 6 hours" />
      <Text role="heading" tone="danger" maxLines={3}>
        {props.e.title}
      </Text>
      <Show when={isCounted(bars())}>
        <Column gap={2}>
          <Show when={marks().length}>
            <Marks small versions={marks()} span={span()} serving={props.env.current?.id ?? null} />
          </Show>
          <DayBars
            bars={bars()}
            hue={props.hue}
            height={96}
            at={null}
            label={`${props.env.project} ${props.env.name}`}
          />
          <Axis span={span()} at={null} every={bars().every} />
        </Column>
      </Show>
      <Actions e={props.e} env={props.env} />
    </Column>
  )
}
