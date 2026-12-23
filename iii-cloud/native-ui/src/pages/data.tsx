/** What an environment keeps: how full each is, who comes in to it, and one of them beside: its copies, its password, a file with all of it. */

import {
  type Accessor,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  type Hue,
  iii,
  type JsonObject,
  Row,
  Scroll,
  Show,
  Spinner,
  Text,
} from '@iii-dev/native-ui'
import type { Env } from '../model/api'
import { hasCopies, restTitle, type Store } from '../model/stores'
import { shortName } from '../model/text'
import { and, MINUTE, why } from '../model/words'
import { now, useWorld, type World } from '../store'
import { EnvFrame } from '../ui/envframe'
import { Bare } from '../ui/house'
import { Heading, How, low, room, Small } from '../ui/parts'
import {
  ExportButton,
  type Keeps,
  Layers,
  Passwords,
  StoreView,
  TWENTY,
  useExport,
  useKeeps,
  Vault,
  vaultsOf,
} from '../ui/vault'

const PANEL = 340
/** The app's rail, the environments down the side, what is around the cards. */
const [RAIL, SIDE, AROUND] = [72, 250, 40]

export function DataPage(props: { params: JsonObject }) {
  const [id, setId] = createSignal(String(props.params.id ?? ''))
  const world = useWorld(() => [id()])
  return (
    <EnvFrame testTag="data" world={world} id={id()} tab="data" onSelect={setId}>
      {(e, hue) => (
        <Show when={e().id} keyed>
          {(_id: string) => <Basement world={world} env={e} hue={hue} first={String(props.params.store ?? '')} />}
        </Show>
      )}
    </EnvFrame>
  )
}
type Element = Parameters<typeof Column>[0]['children']

/** Until it is read, or why it isn't. */
const Read = (props: { keeps: Keeps; hue: Hue; children: Element }) => (
  <Show
    when={props.keeps.stores().value}
    fallback={
      <Show
        when={props.keeps.stores().error}
        fallback={
          <Column weight={1} padding={32} align="center">
            <Spinner />
          </Column>
        }
      >
        {(e) => (
          <Bare
            env={props.keeps.env()}
            hue={props.hue}
            world={props.keeps.world}
            tag="data-failed"
            icon="database"
            title="Couldn’t read what it keeps"
            text={`${why(e())}.`}
          />
        )}
      </Show>
    }
  >
    <Show
      when={props.keeps.all().length}
      fallback={
        <Bare
          env={props.keeps.env()}
          hue={props.hue}
          world={props.keeps.world}
          tag="no-data"
          icon="database"
          title="It keeps nothing"
          text="A database, files or a queue shows here once a version asks for one."
        />
      }
    >
      {props.children}
    </Show>
  </Show>
)

function Basement(props: { world: World; env: Accessor<Env>; hue: Accessor<Hue>; first: string }) {
  const keeps = useKeeps(props.world, props.env)
  const [chosen, choose] = createSignal<string | null>(props.first || null)
  const [worker, setWorker] = createSignal<string | null>(null)
  const phone = () => room() === 'phone'
  const all = keeps.all
  const shown = createMemo(
    () =>
      all().find((s) => s.id === chosen()) ??
      keeps.worst()?.store ??
      all().find((s) => s.kind === 'database' && !s.external) ??
      all()[0] ??
      null,
  )
  const workers = createMemo(() => [...new Set(all().flatMap((s) => s.usedBy))].sort())
  // Who left with a deploy isn't looked at any more.
  createEffect(() => {
    if (worker() && !workers().includes(worker() as string)) setWorker(null)
  })
  const uses = (s: Store) => s.usedBy.includes(worker() ?? '')
  const stopped = () => props.env().status === 'stopped'
  const title = () =>
    keeps.worst()?.title ??
    (stopped() ? 'It is stopped, and what it keeps stays' : restTitle(all(), Math.floor(now() / MINUTE) * MINUTE))
  /** The database whose copies are the ground of the page. */
  const base = createMemo(() => {
    const worst = keeps.worst()
    return [worst?.copies ? worst.store : null, shown(), ...all()].find((s) => s && hasCopies(s)) ?? null
  })
  /** The title is about them: they come first, with the button that makes one. */
  const missed = () => !!keeps.worst()?.copies
  const Copied = () => <Show when={base()}>{(s) => <Layers keeps={keeps} s={s()} named />}</Show>
  const file = useExport(keeps, () => (phone() ? base() : null))
  const open = (s: Store) => {
    if (phone()) void iii.nav.push('store', { id: props.env().id, store: s.id })
    else choose(s.id)
  }
  const One = (at: { id: string; weight?: number }) => (
    <Show when={all().find((s) => s.id === at.id)}>
      {(s) => (
        <Vault
          keeps={keeps}
          s={s()}
          weight={at.weight}
          half={share() < TWENTY}
          selected={worker() ? uses(s()) : !phone() && shown()?.id === at.id}
          apart={!!worker() && !uses(s())}
          onPress={() => open(s())}
        />
      )}
    </Show>
  )
  const vaults = createMemo(() => vaultsOf(all()))
  const pairs = createMemo(() => vaults().rest.flatMap((_, i, of) => (i % 2 ? [] : [of.slice(i, i + 2).join()])))
  /** The big ones stand on one side and the others on the other. */
  const sides = () => room() === 'desk' && !!vaults().wide.length && !!pairs().length
  /** So wide is one of the big ones. */
  const share = () => {
    const w = iii.env.width
    if (phone()) return w - 32
    return sides() ? (w - RAIL - SIDE - PANEL - AROUND) / 2 : w - RAIL - PANEL - 32
  }
  const Wide = () => <For each={vaults().wide}>{(id) => <One id={id} />}</For>
  const Rest = () => (
    <For each={pairs()}>
      {(pair) => (
        <Row gap={8} align="stretch">
          <For each={pair.split(',')}>{(id) => <One id={id} weight={1} />}</For>
        </Row>
      )}
    </For>
  )
  const Whole = () => (
    <Scroll weight={1} gap={16} padding={phone() ? [10, 16, 24, 16] : [14, 16, 24, 16]} testTag="vaults">
      <Column gap={4}>
        <How env={props.env()} hue={props.hue()} world={props.world} />
        <Text role="title" size={phone() ? 28 : 26} maxLines={3} testTag="data-title">
          {title()}
        </Text>
        <Small testTag="data-why" visible={!!keeps.worst()}>
          {keeps.worst()?.detail ?? ''}
        </Small>
        <Small testTag="data-old" tone="warning" visible={!!keeps.stores().error}>
          {`Couldn’t be read again: ${why(keeps.stores().error)}.`}
        </Small>
      </Column>
      <Show when={missed()}>
        <Copied />
      </Show>
      <Show when={workers().length}>
        <Column gap={6}>
          <Row gap={6} wrap testTag="who">
            <For each={workers()}>
              {(w) => (
                <Chip
                  testTag={`user:${w}`}
                  text={shortName(w, 28)}
                  selected={worker() === w}
                  onPress={() => setWorker((on) => (on === w ? null : w))}
                />
              )}
            </For>
          </Row>
          <Small testTag="user-says" visible={!!worker()}>
            {`${worker() ?? ''} uses ${and(all().filter(uses).map(keeps.name))}. Press it again to see them all.`}
          </Small>
        </Column>
      </Show>
      <Show
        when={sides()}
        fallback={
          <Column gap={8}>
            <Wide />
            <Rest />
          </Column>
        }
      >
        <Row gap={8} align="start">
          <Column weight={1} gap={8}>
            <Wide />
          </Column>
          <Column weight={1} gap={8}>
            <Rest />
          </Column>
        </Row>
      </Show>
      <Show when={!missed()}>
        <Copied />
      </Show>
      <Show when={!phone() && all().some((s) => s.logins.length)}>
        <Column gap={12} testTag="passwords">
          <Heading title="PASSWORDS" aside="iii cloud makes them, nobody sees them" />
          <Small testTag="passwords-do">
            {stopped()
              ? 'Who uses one gets the new one when it starts. The old one works until everybody has it.'
              : 'Who uses one starts again with the new one, on the version that serves now. The old one works until everybody has it.'}
          </Small>
          <Passwords keeps={keeps} of={all()} row />
        </Column>
      </Show>
      <Small testTag="data-hint">
        {`${phone() ? 'Press one to see more of it, or to change its password. ' : ''}Read every 5 minutes, files once a day.`}
      </Small>
      <Show when={low()}>
        <Export />
      </Show>
    </Scroll>
  )
  const Export = () => (
    <Show when={file.may() && file.file().value && base()}>
      {(s) => (
        <>
          <Divider />
          <Row gap={8} align="center" padding={low() ? 0 : [10, 16]} testTag="foot">
            <Small weight={1} maxLines={1}>
              {keeps.name(s())}
            </Small>
            <ExportButton keeps={keeps} s={s()} of={file} />
          </Row>
        </>
      )}
    </Show>
  )
  return (
    <Read keeps={keeps} hue={props.hue()}>
      <Show
        when={!phone()}
        fallback={
          <Column weight={1}>
            <Whole />
            <Show when={!low()}>
              <Export />
            </Show>
          </Column>
        }
      >
        <Row weight={1} align="stretch">
          <Column weight={1}>
            <Whole />
          </Column>
          <Divider vertical />
          <Column width={PANEL} testTag="beside">
            <Scroll weight={1} padding={16}>
              <Show when={shown()}>{(s) => <StoreView keeps={keeps} s={s} />}</Show>
            </Scroll>
          </Column>
        </Row>
      </Show>
    </Read>
  )
}

/** One of them by itself, on a phone. */
export function StorePage(props: { params: JsonObject }) {
  const id = String(props.params.id ?? '')
  const world = useWorld(() => [id])
  return (
    <EnvFrame testTag="store" world={world} id={id} tree={false} alone>
      {(e, hue) => <One world={world} env={e} hue={hue} store={String(props.params.store ?? '')} />}
    </EnvFrame>
  )
}
function One(props: { world: World; env: Accessor<Env>; hue: Accessor<Hue>; store: string }) {
  const keeps = useKeeps(props.world, props.env)
  return (
    <Read keeps={keeps} hue={props.hue()}>
      <Scroll weight={1} gap={12} padding={[10, 16, 24, 16]}>
        <How env={props.env()} hue={props.hue()} world={props.world} />
        <Show
          when={keeps.all().find((s) => s.id === props.store)}
          fallback={
            <EmptyState
              testTag="no-store"
              icon="database"
              title="It isn’t here any more"
              description="Somebody removed it, or a deploy did."
            />
          }
        >
          {(s) => <StoreView keeps={keeps} s={s} alone />}
        </Show>
      </Scroll>
    </Read>
  )
}
