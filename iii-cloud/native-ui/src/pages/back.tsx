/** Going back to an earlier version: what comes back with it, what stays as it is, and what it takes away. */

import {
  type Accessor,
  Card,
  Column,
  createMemo,
  createSignal,
  Divider,
  For,
  type Hue,
  IconButton,
  iii,
  type JsonObject,
  Row,
  Scroll,
  Show,
  Spinner,
  Text,
  usePage,
} from '@iii-dev/native-ui'
import { backKey, goBack, isBusy } from '../actions'
import type { Changes, Env, Preview } from '../model/api'
import { isBad } from '../model/day'
import { countOf, fewer, servedFor, type Turn } from '../model/deploys'
import { type Back, backTo, inTheWay, wayBack } from '../model/versions'
import { and, grouped, lasting, many, titleOf, why } from '../model/words'
import { changesAsk, FN, now, previewAsk, useRead, useWorld, type World } from '../store'
import { DayBars } from '../ui/clock'
import { Heading, HoldButton, room, Whose } from '../ui/parts'
import { Release } from '../ui/release'
import { ChangeList, FileChange, type History, Sent, useHistory } from '../ui/version'
import { EnvScreen } from './deploy'

export function BackPage(props: { params: JsonObject }) {
  const env = String(props.params.env ?? '')
  const world = useWorld(() => [env])
  return (
    <EnvScreen world={world} id={env} testTag="back">
      {(e, hue) => (
        <Going world={world} env={e} hue={hue} to={typeof props.params.to === 'string' ? props.params.to : null} />
      )}
    </EnvScreen>
  )
}

function Going(props: { world: World; env: Accessor<Env>; hue: Accessor<Hue>; to: string | null }) {
  const me = usePage()
  const h = useHistory(props.world, props.env)
  const [to, setTo] = createSignal(props.to)
  const all = () => h.all()
  const choices = createMemo(() => backTo(all()))
  const back = createMemo(() => wayBack(all(), to() ?? undefined))
  const at = () => choices().findIndex((d) => d.id === back()?.target.id)
  const step = (by: number) => {
    const next = choices()[at() + by]
    if (next) setTo(next.id)
  }
  const wide = () => room() !== 'phone'
  const [file, setFile] = createSignal<string | null>(null)
  const go = async (b: Back) => {
    if (await goBack(props.env(), b)) iii.nav.pop(me)
  }
  return (
    <Column weight={1}>
      <Scroll weight={1}>
        <Column gap={20} padding={wide() ? [20, 24, 28, 24] : [16, 16, 24, 16]}>
          <Whose env={props.env()} hue={props.hue()} strong />
          <Show when={back()} fallback={<Nowhere history={h} />}>
            {(b) => (
              <>
                <Row gap={12} align="start">
                  <Column weight={1} gap={4}>
                    <Text role="title" size={wide() ? 26 : 28} maxLines={2} testTag="back-title">
                      {`Back to #${b().target.number}`}
                    </Text>
                    <Text tone="secondary" maxLines={3}>
                      {titleOf(b().target, all())}
                    </Text>
                    <Sent history={h} d={b().target} />
                  </Column>
                  <Show when={choices().length > 1}>
                    <Row>
                      <IconButton
                        testTag="earlier"
                        icon="chevron-left"
                        label="An earlier version"
                        enabled={at() < choices().length - 1}
                        onPress={() => step(1)}
                      />
                      <IconButton
                        testTag="later"
                        icon="chevron-right"
                        label="A later version"
                        enabled={at() > 0}
                        onPress={() => step(-1)}
                      />
                    </Row>
                  </Show>
                </Row>
                <Row gap={12} align="stretch" testTag="both">
                  <Side history={h} id={b().target.id} word="Comes back" hue={props.hue()} />
                  <Side history={h} id={b().serving.id} word="Serves now" hue={props.hue()} />
                </Row>
                <Show when={`${b().target.id} ${b().serving.id}`} keyed>
                  {(_pair: string) => (
                    <Row gap={28} align="start">
                      <Column weight={1} gap={20}>
                        <Stays env={props.env()} target={b().target.id} />
                        <Show when={!wide()}>
                          <Differs history={h} back={b()} onFile={setFile} file={file()} />
                        </Show>
                      </Column>
                      <Show when={wide()}>
                        <Column weight={1} gap={20}>
                          <Differs history={h} back={b()} onFile={setFile} file={file()} />
                        </Column>
                      </Show>
                    </Row>
                  )}
                </Show>
              </>
            )}
          </Show>
        </Column>
      </Scroll>
      <Show when={props.env().status === 'active' && back()}>
        {(b) => (
          <>
            <Divider />
            <Column gap={6} padding={[12, 16]}>
              <Row>
                <HoldButton
                  testTag="hold-back"
                  weight={1}
                  production={props.env().production}
                  icon="undo-2"
                  loading={isBusy(backKey(props.env()))}
                  onHeld={() => void go(b())}
                >
                  {`Hold to go back to #${b().target.number}`}
                </HoldButton>
              </Row>
              <Text role="small" tone="muted" align="center" maxLines={3} testTag="then">
                {`#${b().serving.number} serves until it is live.${props.env().branch ? ` The next push to ${props.env().branch} goes live over it.` : ''}`}
              </Text>
            </Column>
          </>
        )}
      </Show>
    </Column>
  )
}

/** Why there is no way back now. */
function Nowhere(props: { history: History }) {
  const blocked = () => inTheWay(props.history.all())
  const read = () => props.history.kept()
  return (
    <Show when={read().value !== null || read().error !== null} fallback={<Spinner />}>
      <Text role="title" size={26} maxLines={4} testTag="nowhere">
        {read().value === null
          ? `The versions couldn’t be read: ${why(read().error)}`
          : blocked()
            ? `#${blocked()?.number} is on its way or waits for an answer. Going back can come after it`
            : 'There is no earlier version to go back to'}
      </Text>
    </Show>
  )
}

/** One of the two: its "i", how long it served and what failed meanwhile. */
function Side(props: { history: History; id: string; word: string; hue: Hue }) {
  const h = () => props.history
  const turn = createMemo<Turn | undefined>(() =>
    h()
      .turns()
      .find((t) => t.d.id === props.id),
  )
  return (
    <Show when={turn()}>
      {(t) => {
        const bars = createMemo(() => h().served(t()))
        const counted = () => countOf(bars())
        const served = () => servedFor(t(), now())
        return (
          <Card weight={1} testTag={`side:${t().d.number}`} gap={8} selected={!t().d.current}>
            <Text role="small" tone="muted" maxLines={1}>
              {props.word}
            </Text>
            <Row gap={8} align="center">
              <Release state={t().d.current ? 'live' : 'past'} size="large" />
              <Column weight={1}>
                <Text role="heading" maxLines={1}>
                  {`#${t().d.number}`}
                </Text>
                <Text role="codeSmall" tone="muted" maxLines={1}>
                  {t().d.sha?.slice(0, 7) ?? 'no commit'}
                </Text>
              </Column>
            </Row>
            <Show when={bars()}>
              {(b) => (
                <DayBars
                  testTag={`bars:${t().d.number}`}
                  bars={fewer(b(), room() === 'phone' ? 24 : 80)}
                  hue={props.hue}
                  height={48}
                  at={null}
                  label={`Requests while #${t().d.number} served`}
                />
              )}
            </Show>
            <Text role="small" maxLines={2}>
              {t().d.current ? `Serving for ${lasting(served() ?? 0)}` : `Served ${lasting(served() ?? 0)}`}
            </Text>
            <Show
              when={counted()}
              fallback={
                <Text role="small" tone="faint" maxLines={2}>
                  Its requests aren’t counted any more
                </Text>
              }
            >
              {(c) => (
                <Text role="small" tone={isBad(c().requests, c().errors) ? 'danger' : 'muted'} maxLines={2}>
                  {c().errors
                    ? `${grouped(c().errors)} of ${grouped(c().requests)} failed`
                    : `${many(c().requests, 'request')}, none failed`}
                </Text>
              )}
            </Show>
          </Card>
        )
      }}
    </Show>
  )
}

/** `Code, worker images and config version 8.` */
const sentence = (of: readonly string[]): string => {
  const all = and(of, 12)
  return `${all.charAt(0).toUpperCase()}${all.slice(1)}.`
}

/** What iii cloud says comes back and stays, in its words. */
function Stays(props: { env: Env; target: string }) {
  const kept = useRead<Preview>(() => previewAsk(props.env, props.target))
  const Part = (part: { title: string; of: readonly string[]; testTag: string; loud?: boolean }) => (
    <Show when={part.of.length}>
      <Column gap={6} testTag={part.testTag}>
        <Heading title={part.title} />
        <Text tone={part.loud ? 'attention' : 'default'} maxLines={8}>
          {part.loud ? part.of.join(' ') : sentence(part.of)}
        </Text>
      </Column>
    </Show>
  )
  return (
    <Show
      when={kept().value}
      fallback={
        <Show when={kept().error} fallback={<Spinner padding={4} />}>
          {(e) => (
            <Text tone="warning" maxLines={4} testTag="no-preview">
              {`iii cloud didn’t say what comes back: ${why(e())}`}
            </Text>
          )}
        </Show>
      }
    >
      {(p) => (
        <Column gap={18}>
          <Part testTag="returns" title="COMES BACK" of={p().returns} />
          <Part testTag="stays" title="STAYS AS IT IS NOW" of={p().stays} />
          <Part testTag="effects" title="KNOW BEFORE" of={p().effects} loud />
          <Text role="small" tone="muted" maxLines={3} visible={!!p().queue}>
            {p().queue ?? ''}
          </Text>
        </Column>
      )}
    </Show>
  )
}

/** What is not the same in the two: the commits it takes away, then each file and setting. */
function Differs(props: { history: History; back: Back; file: string | null; onFile: (path: string | null) => void }) {
  const env = () => props.history.env()
  const world = () => props.history.world
  const [from, to] = [props.back.serving.id, props.back.target.id]
  const changes = useRead<Changes>(() => (world().can(FN.changes) ? changesAsk(env(), from, to) : null))
  const undone = () => changes().value?.undone ?? []
  const readable = () => world().can(FN.file)
  /** A desk has room for the first one from the start. */
  const open = () =>
    readable() ? (props.file ?? (room() === 'desk' ? changes().value?.files.find((f) => !f.secret)?.path : null)) : null
  return (
    <>
      <Show when={undone().length}>
        <Column gap={6} testTag="undone">
          <Heading title="TAKES AWAY" aside={many(undone().length, 'commit')} />
          <For each={undone().slice(0, 5)}>
            {(c) => (
              <Row gap={8} align="center">
                <Text role="codeSmall" tone="muted">
                  {c.sha.slice(0, 7)}
                </Text>
                <Text weight={1} maxLines={2}>
                  {c.message}
                </Text>
                <Text role="small" tone="muted" maxLines={1}>
                  {c.author}
                </Text>
              </Row>
            )}
          </For>
          <Text role="small" tone="muted" visible={undone().length > 5}>
            {`And ${undone().length - 5} more`}
          </Text>
        </Column>
      </Show>
      <ChangeList
        env={env()}
        world={world()}
        title="WHAT CHANGES"
        from={from}
        to={to}
        most={8}
        onFile={readable() ? (path) => props.onFile(props.file === path ? null : path) : undefined}
      />
      <Show when={open()} keyed>
        {(path: string) => <FileChange env={env()} path={path} from={from} to={to} />}
      </Show>
    </>
  )
}
