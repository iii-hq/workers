/** The first page: what needs me on a phone, everybody beside one of them on a fold, everybody's day on a desk. */

import {
  Column,
  createEffect,
  createMemo,
  createSignal,
  type Hue,
  IconButton,
  type IconName,
  iii,
  type JSX,
  ListDetail,
  Match,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import type { Env } from '../model/api'
import { isCounted, lastHours } from '../model/day'
import { type Need, needsOfAll } from '../model/needs'
import { reuse, sameList } from '../model/same'
import { many } from '../model/words'
import { again, headOf, unseenIn, useWaiting, useWorld, type World } from '../store'
import { LooseCards, WereLoose } from '../ui/agent'
import { mayBegin, openNew } from '../ui/begin'
import { DayBars } from '../ui/clock'
import { EnvRow } from '../ui/envrow'
import { Gate } from '../ui/gate'
import { useKept } from '../ui/kept'
import { NeedCard } from '../ui/need'
import { Each, huesOf, room, Silence } from '../ui/parts'
import { Agents, AgentsRow } from './agents'
import { worstFirst } from './day'
import { MomentView } from './env'
import { Home } from './home'
import { Today } from './today'
import { Versions } from './versions'

export function RootPage() {
  const world = useWorld()
  const hue = createMemo(() => huesOf(world.projects()))
  const waiting = useWaiting(world)
  const [tab, setTab] = createSignal(0)
  let more: NodeRef | null = null

  const subtitle = () => {
    if (!world.ready() || !world.projects().length) return null
    // Of the teams that were read: what another one has isn't in the count.
    const unseen = unseenIn(world)
    const teams = (world.look().value?.teams ?? []).filter((t) => !unseen.includes(t.name))
    const whose = teams.length === 1 ? teams[0].name : many(teams.length, 'team')
    return `${whose} · ${many(world.projects().length, 'project')}, ${many(world.envs().length, 'environment')}`
  }
  const menu = async () => {
    const who = world.look().value?.who
    type Item = readonly [string, IconName, () => unknown]
    const items: readonly Item[] = [
      ...(mayBegin(world) ? [['New project', 'plus', openNew] satisfies Item] : []),
      ...(world.projects().length
        ? [['Who changed what', 'history', () => iii.nav.push('activity')] satisfies Item]
        : []),
      ...(world.look().value?.sign === 'in' && !world.look().value?.key
        ? [['Computers', 'monitor', () => iii.nav.push('computers')] satisfies Item]
        : []),
      ['Read it again', 'refresh-cw', () => again()],
    ]
    const i = await iii.ui.actionMenu(more, {
      ...(who ? { title: `Signed in as ${who}` } : {}),
      actions: items.map(([label, icon]) => ({ label, icon })),
    })
    await items[i]?.[2]()
  }
  const actions = (): JSX.Element => (
    <>
      <Show when={world.projects().length > 0 && room() === 'desk'}>
        <Segmented
          testTag="tab"
          compact
          options={['Today', 'Versions', 'Agents']}
          selected={tab()}
          onSelect={(i: number) => setTab(i)}
        />
      </Show>
      <Show when={world.projects().length > 0 && room() !== 'desk'}>
        <IconButton
          testTag="to-day"
          icon="chart-column"
          label="Everyone’s day"
          onPress={() => void iii.nav.push('day')}
        />
        <IconButton
          testTag="to-versions"
          icon="git-commit-horizontal"
          label="What is where"
          onPress={() => void iii.nav.push('versions')}
        />
      </Show>
      <IconButton
        testTag="more"
        icon="ellipsis-vertical"
        label="More"
        ref={(node) => {
          more = node
        }}
        onPress={() => void menu()}
      />
    </>
  )
  return (
    <Page testTag="root" title="iii cloud" subtitle={subtitle()} actions={actions()} top={<Silence world={world} />}>
      <Gate world={world}>
        <Show
          when={room() === 'phone'}
          fallback={
            <Show when={room() === 'desk'} fallback={<Fold world={world} hue={hue()} />}>
              <Choose>
                <Match when={tab() === 0}>
                  <Today world={world} hue={hue()} waiting={waiting} />
                </Match>
                <Match when={tab() === 1}>
                  <Versions world={world} />
                </Match>
                <Match when={tab() === 2}>
                  <Agents world={world} hue={hue()} />
                </Match>
              </Choose>
            </Show>
          }
        >
          <Home world={world} hue={hue()} waiting={waiting} />
        </Show>
      </Gate>
    </Page>
  )
}

/** A fold opened: everybody down one side with their last hours, the one chosen on the other. */
function Fold(props: { world: World; hue: (id: string) => Hue }) {
  const w = () => props.world
  const envs = createMemo(() => worstFirst(w().envs(), w()), [], { equals: sameList })
  const [chosen, setChosen] = useKept<string | null>('fold', null)
  // The one that asks the most is open at first, and stays: a change elsewhere never takes the page away.
  createEffect(() => {
    if (chosen() === null && envs().length) setChosen(envs()[0].id)
  })
  const env = createMemo(() => envs().find((e) => e.id === chosen()) ?? envs()[0])
  const needs = createMemo<readonly Need[]>(
    (old) => reuse(old, needsOfAll(w().projects(), w().agents(), w().known, w().back)),
    [],
  )
  const head = createMemo(() => headOf(w(), needs()))
  return (
    <ListDetail
      testTag="fold"
      showDetail
      list={
        <Scroll weight={1}>
          <Column gap={4} padding={[16, 0]}>
            <Column gap={2} padding={[0, 16, 12, 16]} testTag="headline">
              <Text role="title">{head().title}</Text>
              <Text role="small" tone="secondary">
                {head().detail}
              </Text>
            </Column>
            <Column gap={12} padding={[0, 16, 12, 16]}>
              <LooseCards world={w()} hue={props.hue} />
              {/* What else needs the person is told by its environment; this one looks well there. */}
              <Each of={needs().filter((n) => n.kind === 'back')} id={(n) => n.key}>
                {(n) => <NeedCard need={n()} world={w()} hue={props.hue(n().env.projectId)} waiting={null} />}
              </Each>
              <AgentsRow world={w()} />
              <WereLoose world={w()} hue={props.hue} />
            </Column>
            <Each of={envs()} id={(e) => e.id} first={0} step={2}>
              {(e) => (
                <FoldRow
                  env={e()}
                  world={w()}
                  hue={props.hue(e().projectId)}
                  selected={env()?.id === e().id}
                  onPress={() => setChosen(e().id)}
                />
              )}
            </Each>
          </Column>
        </Scroll>
      }
      detail={
        <Show when={env()?.id} keyed>
          {(id: string) => (
            <MomentView
              named
              world={w()}
              env={() => (w().env(id) ?? env()) as Env}
              hue={() => props.hue((w().env(id) ?? env())?.projectId ?? '')}
            />
          )}
        </Show>
      }
    />
  )
}

function FoldRow(props: { env: Env; world: World; hue: Hue; selected: boolean; onPress: () => void }) {
  const day = createMemo(() => props.world.bars(props.env))
  const bars = createMemo(() => lastHours(day(), 6))
  return (
    <Column gap={0}>
      <EnvRow env={props.env} world={props.world} selected={props.selected} onPress={props.onPress} named />
      <Show when={isCounted(bars())}>
        <Row padding={[0, 16, 8, 44]}>
          <DayBars
            bars={bars()}
            hue={props.hue}
            height={28}
            at={null}
            label={`${props.env.project} ${props.env.name}, the last six hours`}
          />
        </Row>
      </Show>
    </Column>
  )
}
