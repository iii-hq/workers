/** The log of an environment: what it says, once each, then every line of it. */

import {
  type Accessor,
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  type Hue,
  iii,
  type JsonObject,
  ListDetail,
  Row,
  Show,
} from '@iii-dev/native-ui'
import { type Env, num } from '../model/api'
import type { Sentence } from '../model/logs'
import type { LogLine } from '../model/logs-lines'
import { isLive, type Window } from '../model/logs-read'
import { wentLive } from '../model/versions'
import { SECOND } from '../model/words'
import { now, useWorld, type World } from '../store'
import { EnvFrame } from '../ui/envframe'
import { Book } from '../ui/logbook'
import { Head, SearchField, VIEWS } from '../ui/loghead'
import { LineView, lineOf } from '../ui/logline'
import { KEYS, SIDE, type Stream, StreamColumn, useStream } from '../ui/loglines'
import { type LogPlace, useLogPlace, type View, worst } from '../ui/logplace'
import { Asleep, HandAll, SaidColumn, SaidDesk, SentenceSteps, SentenceView } from '../ui/logsaid'
import { room } from '../ui/parts'

export function LogsPage(props: { params: JsonObject }) {
  const [id, setId] = createSignal(String(props.params.id ?? ''))
  const world = useWorld(() => [id()])
  const [from, to] = [num(props.params.from), num(props.params.to)]
  const version = typeof props.params.deployment === 'string' ? props.params.deployment : null
  const window: Window = from !== null && to !== null && from < to ? { from, to } : { hours: 3 }
  const [place, setPlace] = createSignal<LogPlace | null>(null)
  const lined = () => place()?.view() === 'lines' || place()?.view() === 'lanes'
  let stream: Stream | undefined
  return (
    <EnvFrame
      testTag="logs"
      world={world}
      id={id()}
      tab="logs"
      onSelect={(next) => {
        place()?.setOpen(null)
        place()?.setLine(null)
        place()?.ask({ worker: null, version: null })
        setId(next)
      }}
      tree={room() === 'desk' && iii.env.width >= SIDE}
      shortcuts={lined() ? [...KEYS] : []}
      onShortcut={(key) => stream?.key(key)}
    >
      {(e, hue) => (
        // A desktop loses the height of a list and its answer that stand right in a row.
        <Column weight={1}>
          <Log
            world={world}
            env={e}
            hue={hue}
            window={window}
            // The log of a version is read from its first word; any other opens on what it says.
            view={props.params.view === 'lines' || version ? 'lines' : 'said'}
            version={version}
            onPlace={(p, s) => {
              stream = s
              setPlace(p)
              if (typeof props.params.worker === 'string') p.ask({ worker: props.params.worker })
            }}
          />
        </Column>
      )}
    </EnvFrame>
  )
}

function Log(props: {
  world: World
  env: Accessor<Env>
  hue: Accessor<Hue>
  window: Window
  view: View
  version: string | null
  onPlace: (place: LogPlace, stream: Stream) => void
}) {
  const p = useLogPlace(
    props.world,
    props.env,
    props.hue,
    { window: props.window, view: props.view, version: props.version },
    () => room() === 'desk',
  )
  const stream = useStream(p, isLive(props.window) ? null : props.window.from)
  props.onPlace(p, stream)
  const two = createMemo(() => wentLive(p.deployments()).length > 1)
  /** An older worker tells no sentences. A book needs two pages and two versions, and columns a desk: a window that got smaller goes back to the lines. */
  const views = createMemo(() =>
    VIEWS.filter((v) => (!v.in || v.in === room()) && (v.id !== 'said' || p.folds()) && (v.id !== 'both' || two())),
  )
  createEffect(() => {
    if (!views().some((v) => v.id === p.view())) p.setView('lines')
  })
  const toLines = (at: number) => {
    p.setLine(null)
    p.setOpen(null)
    p.setView('lines')
    // A little before it, so that what led to it is there too.
    stream.goTo(at - 2 * SECOND)
  }
  const Open = () => (
    <Show
      when={p.line()}
      fallback={
        <Show when={p.sentence()}>
          {(s: Accessor<Sentence>) => (
            <Column weight={1}>
              <SentenceView place={p} sentence={s} onLine={(l) => p.setLine(lineOf(l, s()))} />
              <Divider />
              <SentenceSteps place={p} sentence={s} onLines={() => toLines(s().last ?? s().first ?? now())} />
            </Column>
          )}
        </Show>
      }
    >
      {(l: Accessor<LogLine>) => (
        <LineView place={p} line={l} onLines={p.view() === 'lines' || p.view() === 'lanes' ? undefined : toLines} />
      )}
    </Show>
  )
  const go = (view: View) => {
    p.setLine(null)
    p.setOpen(null)
    p.setView(view)
  }
  const phone = () => room() === 'phone'
  const shorts = () => views().some((v) => v.id === 'said')
  const open = () => !!(p.line() || p.sentence())
  const Heads = () => <Head place={p} views={views()} onView={go} />
  /** What it says in short, and what a person does about it. */
  const Said = (said: { desk?: boolean }) => (
    <Column weight={1}>
      <Show when={said.desk} fallback={<SaidColumn place={p} />}>
        <SaidDesk place={p} />
      </Show>
      <Divider />
      <Row gap={8} align="center" padding={phone() ? [12, 16] : [8, 16]} testTag="said-foot">
        <Show when={phone()} fallback={<SearchField place={p} />}>
          <Button
            testTag="every-line"
            kind="outline"
            icon="chevrons-up-down"
            weight={p.world.canHand() && worst(p.shown()).length ? undefined : 1}
            onPress={() => go('lines')}
          >
            Every line
          </Button>
        </Show>
        <Show when={p.world.canHand()}>
          <HandAll place={p} weight={phone() ? 1 : undefined} short={phone()} />
        </Show>
      </Row>
    </Column>
  )
  return (
    <Show
      when={room() === 'desk'}
      fallback={
        <Column weight={1}>
          <Show when={!phone()}>
            <Asleep place={p} />
            <Heads />
          </Show>
          <ListDetail
            weight={1}
            listTitle="Log"
            showDetail={p.view() !== 'both' && open()}
            listFill
            onDismiss={() => {
              // From a line of a sentence back to the sentence.
              if (p.line()) p.setLine(null)
              else p.setOpen(null)
            }}
            list={
              <Column weight={1}>
                <Show when={phone()}>
                  <Asleep place={p} />
                  <Heads />
                </Show>
                <Show when={p.view() !== 'said'} fallback={<Said />}>
                  <Show
                    when={p.view() === 'both'}
                    fallback={
                      <StreamColumn
                        place={p}
                        stream={stream}
                        tight={open() && !phone()}
                        onShort={phone() && shorts() ? () => go('said') : undefined}
                      />
                    }
                  >
                    <Book place={p} stream={stream} line={<Open />} />
                  </Show>
                </Show>
              </Column>
            }
            detail={<Open />}
          />
        </Column>
      }
    >
      <Asleep place={p} />
      <Heads />
      <Row weight={1} align="stretch">
        <Column weight={1}>
          <Show when={p.view() !== 'said'} fallback={<Said desk />}>
            <Show when={p.view() === 'lanes'} fallback={<StreamColumn place={p} stream={stream} />}>
              <StreamColumn place={p} stream={stream} lanes />
            </Show>
          </Show>
        </Column>
        {/* Until a line is picked its width is the lines' own. */}
        <Show when={open()}>
          <Divider vertical />
          <Column width={360} testTag="panel">
            <Open />
          </Column>
        </Show>
      </Row>
    </Show>
  )
}
