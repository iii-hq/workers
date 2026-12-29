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
  Show,
  Spinner,
  Text,
  usePage,
} from '@iii-dev/native-ui'
import { backKey, goBack, isBusy, versionKey, waitsFor } from '../actions'
import type { Changes, Deployment, Env, Preview } from '../model/api'
import { isBad } from '../model/day'
import { type Count, fewer, servedFor, type Turn, timeOf, wayOf } from '../model/deploys'
import { type Back, backTo, inTheWay, wayBack } from '../model/versions'
import { and, grouped, lasting, many, titleOf, why } from '../model/words'
import { answerOf, FN, type Kept, now, previewAsk, useRead, useWait, useWorld, type World } from '../store'
import { DayBars } from '../ui/clock'
import { EnvFrame } from '../ui/envframe'
import { Footed, Heading, HoldButton, How, room, Small } from '../ui/parts'
import { Release } from '../ui/release'
import { type History, OpenChanges, pairOf, Sent, useHistory } from '../ui/version'

export function BackPage(props: { params: JsonObject }) {
  const env = String(props.params.env ?? '')
  const world = useWorld(() => [env])
  return (
    <EnvFrame world={world} id={env} testTag="back">
      {(e, hue) => (
        <Going world={world} env={e} hue={hue} to={typeof props.params.to === 'string' ? props.params.to : null} />
      )}
    </EnvFrame>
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
  const preview = useRead<Preview>(() => {
    const b = back()
    return b && previewAsk(props.env(), b.target.id)
  })
  const pair = () => {
    const b = back()
    return b && pairOf(props.world, props.env(), b.serving.id, b.target.id)
  }
  const changes = useRead<Changes>(() => pair()?.changes ?? null)
  /** What of it isn't known: not read yet, or refused. */
  const lacks = () => (!preview().value ? 'what comes back' : pair() && !changes().value ? 'what changes' : null)
  const waits = useWait(
    () => (answerOf(preview()) === undefined || (pair() && answerOf(changes()) === undefined)) && back()?.target.id,
  )
  const way = () =>
    wayOf(all(), props.world.bars(props.env()), props.world.known(props.env().id).vitals, back()?.target.id)
  /** All that is known of how it was speaks for it: the brightest thing to do is that, and no other. */
  const sound = () => {
    const turn = h.turns().find((t) => t.d.id === back()?.target.id)
    const c = (turn && h.count(turn)) ?? way()?.count
    return !!c?.requests && !isBad(c.requests, c.errors) && !way()?.bad
  }
  const wide = () => room() !== 'phone'
  const [file, setFile] = createSignal<string | null>(null)
  return (
    <Column weight={1}>
      <Footed
        gap={20}
        padding={wide() ? [20, 24, 28, 24] : [16, 16, 24, 16]}
        foot={
          <Show when={props.world.can(FN.write) && props.env().status === 'active' && back()}>
            {(b) => (
              <>
                <Divider />
                <Column gap={6} padding={[12, 16]}>
                  <Row>
                    <HoldButton
                      testTag="hold-back"
                      weight={1}
                      kind={sound() ? 'primary' : 'outline'}
                      production={props.env().production}
                      icon="undo-2"
                      enabled={!waits()}
                      loading={isBusy(versionKey(props.env()))}
                      looking={waitsFor(backKey(props.env()), versionKey(props.env()))}
                      what={[props.env(), b()]}
                      send={goBack}
                      onSent={(done) => done && iii.nav.pop(me)}
                    >
                      {`Hold to go back to #${b().target.number}`}
                    </HoldButton>
                  </Row>
                  <Small align="center" maxLines={4} testTag="then">
                    {waits()
                      ? `Reading ${lacks()}…`
                      : `${way()?.doubt ? `${way()?.doubt} ` : ''}${lacks() ? `Couldn’t read ${lacks()}. ` : ''}#${b().serving.number} serves until then.${props.env().branch ? ` A push to ${props.env().branch} replaces it.` : ''}`}
                  </Small>
                </Column>
              </>
            )}
          </Show>
        }
      >
        <How env={props.env()} hue={props.hue()} world={props.world} />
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
                <Side history={h} id={b().target.id} word="Comes back" hue={props.hue()} part={way()?.count} />
                <Side history={h} id={b().serving.id} word="Serves now" hue={props.hue()} />
              </Row>
              <Show when={`${b().target.id} ${b().serving.id}`} keyed>
                {(_pair: string) => (
                  <Row gap={28} align="start">
                    <Column weight={1} gap={20}>
                      <Stays of={preview()} waits={waits()} />
                      <Show when={!wide()}>
                        <Differs history={h} back={b()} of={changes()} onFile={setFile} file={file()} />
                      </Show>
                    </Column>
                    <Show when={wide()}>
                      <Column weight={1} gap={20}>
                        <Differs history={h} back={b()} of={changes()} onFile={setFile} file={file()} />
                      </Column>
                    </Show>
                  </Row>
                )}
              </Show>
            </>
          )}
        </Show>
      </Footed>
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

const shaOf = (d: Deployment) => d.sha?.slice(0, 7) ?? 'no commit'
/** One of the two: its "i", how long it served and what failed meanwhile. */
function Side(props: {
  history: History
  id: string
  word: string
  hue: Hue
  /** Of one from before all that is counted: how it was in the part that is. */
  part?: Count | null
}) {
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
        const counted = createMemo(() => h().count(t()) ?? props.part)
        const served = () => servedFor(t(), now())
        return (
          <Card weight={1} testTag={`side:${t().d.number}`} gap={8} selected={!t().d.current}>
            <Small maxLines={1}>{props.word}</Small>
            <Row gap={8} align="center" a11yLabel={`#${t().d.number}, ${shaOf(t().d)}`}>
              <Release state={t().d.current ? 'live' : 'past'} size="large" label={null} />
              <Column weight={1}>
                <Text role="heading" maxLines={1}>
                  {`#${t().d.number}`}
                </Text>
                <Text role="codeSmall" tone="muted" maxLines={1}>
                  {shaOf(t().d)}
                </Text>
              </Column>
            </Row>
            <Show when={counted() && bars()}>
              {(b) => (
                <DayBars
                  testTag={`bars:${t().d.number}`}
                  bars={fewer(b(), room() === 'phone' ? 24 : 80)}
                  hue={props.hue}
                  height={48}
                  at={null}
                  label={`While #${t().d.number} served`}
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
                  {h().unsaid(t()) ?? ''}
                </Text>
              }
            >
              {(c) => (
                <Text role="small" tone={isBad(c().requests, c().errors) ? 'danger' : 'muted'} maxLines={2}>
                  {c().errors
                    ? `${grouped(c().errors)} of ${grouped(c().requests)} failed${timeOf(c(), served())}`
                    : `${many(c().requests, 'request')}${timeOf(c(), served())}, none failed`}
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
function Stays(props: { of: Kept<Preview>; waits: boolean }) {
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
      when={props.of.value}
      fallback={
        <Show when={props.of.error || !props.waits} fallback={<Spinner padding={4} />}>
          <Text tone="warning" maxLines={4} testTag="no-preview">
            {`Couldn’t read what comes back${props.of.error ? `: ${why(props.of.error)}` : ''}`}
          </Text>
        </Show>
      }
    >
      {(p) => (
        <Column gap={18}>
          <Part testTag="returns" title="COMES BACK" of={p().returns} />
          <Part testTag="stays" title="STAYS AS IT IS NOW" of={p().stays} />
          <Part testTag="effects" title="KNOW BEFORE" of={p().effects} loud />
          <Small maxLines={3} visible={!!p().queue}>
            {p().queue ?? ''}
          </Small>
        </Column>
      )}
    </Show>
  )
}

/** What is not the same in the two: the commits it takes away, then each file and setting. */
function Differs(props: {
  history: History
  back: Back
  of: Kept<Changes>
  file: string | null
  onFile: (path: string | null) => void
}) {
  const undone = () => props.of.value?.undone ?? []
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
                <Small maxLines={1}>{c.author}</Small>
              </Row>
            )}
          </For>
          <Small visible={undone().length > 5}>{`And ${undone().length - 5} more`}</Small>
        </Column>
      </Show>
      <OpenChanges
        of={pairOf(props.history.world, props.history.env(), props.back.serving.id, props.back.target.id)}
        title="WHAT CHANGES"
        most={8}
        file={props.file}
        onFile={props.onFile}
      />
    </>
  )
}
