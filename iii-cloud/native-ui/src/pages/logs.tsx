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
  Page,
  Row,
  Show,
} from '@iii-dev/native-ui'
import { type Env, num } from '../model/api'
import type { Sentence } from '../model/logs'
import type { LogLine } from '../model/logs-lines'
import { isLive, type Window } from '../model/logs-read'
import { SECOND } from '../model/words'
import { now, useWorld, type World } from '../store'
import { EnvFrame } from '../ui/envframe'
import { Book } from '../ui/logbook'
import { Head, SearchField, VIEWS } from '../ui/loghead'
import { LineView, lineOf } from '../ui/logline'
import { KEYS, Moves, SIDE, type Stream, StreamColumn, useStream } from '../ui/loglines'
import { keepTold, type LogPlace, toldBefore, useLogPlace, type View, worst } from '../ui/logplace'
import { Asleep, HandAll, SaidColumn, SaidDesk, SentenceSteps, SentenceView } from '../ui/logsaid'
import { Deed, Deeds, low, room, share } from '../ui/parts'

export function LogsPage(props: { params: JsonObject }) {
  const [id, setId] = createSignal(String(props.params.id ?? ''))
  const world = useWorld(() => [id()])
  const [from, to] = [num(props.params.from), num(props.params.to)]
  const version = typeof props.params.deployment === 'string' ? props.params.deployment : null
  const fixed: Window | null = from !== null && to !== null && from < to ? { from, to } : null
  // Nobody asked for anything in particular: it is told as it was told last, and first in short.
  const before = fixed || version || props.params.view ? undefined : toldBefore(id())
  const window: Window = fixed ?? before?.window ?? { hours: 3 }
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
            view={props.params.view === 'lines' || version ? 'lines' : (before?.view ?? 'said')}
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
  createEffect(() => keepTold(p.env().id, p.view(), p.window()))
  const views = createMemo(() => VIEWS.filter((v) => p.can(v.id)))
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
          {(s: Accessor<Sentence>) => {
            const Steps = () => (
              <SentenceSteps place={p} sentence={s} onLines={() => toLines(s().last ?? s().first ?? now())} />
            )
            return (
              <Column weight={1}>
                <SentenceView place={p} sentence={s} onLine={(l) => p.setLine(lineOf(l, s()))}>
                  <Show when={low()}>
                    <Steps />
                  </Show>
                </SentenceView>
                <Show when={!low()}>
                  <Divider />
                  <Steps />
                </Show>
              </Column>
            )
          }}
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
  const desk = () => room() === 'desk'
  const shorts = () => p.can('said')
  const open = () => !!(p.line() || p.sentence())
  /** On a page too low for both, what stands over the sentences scrolls away with them. */
  const inside = () => low() && p.view() === 'said' && !!p.said().value
  const Heads = () => (
    <Head
      place={p}
      views={views()}
      onView={go}
      tight={low() && open()}
      moves={
        <Show when={low() && (p.view() === 'lines' || p.view() === 'lanes')}>
          <Moves stream={stream} tight={open()} />
        </Show>
      }
    />
  )
  const given = () => p.world.canHand() && worst(p.shown()).length > 0
  /** What a person does about what it says; on a phone the words are looked for among the lines. */
  const SaidFoot = () => (
    <Deeds padding={inside() ? 0 : phone() ? [12, 16] : [8, 16]} testTag="said-foot">
      <Show when={!phone() || p.typing()}>
        <Deed line>
          <SearchField place={p} />
        </Deed>
      </Show>
      <Show when={phone()}>
        <Deed own={given()}>
          <Button
            testTag="every-line"
            kind="outline"
            icon="chevrons-up-down"
            weight={given() ? undefined : share()}
            onPress={() => go('lines')}
          >
            Every line
          </Button>
        </Deed>
      </Show>
      <Show when={p.world.canHand()}>
        <HandAll place={p} fill={phone()} short={phone()} />
      </Show>
    </Deeds>
  )
  /** What it says in short. */
  const Said = () => (
    <Column weight={1}>
      <Show
        when={desk()}
        fallback={
          <SaidColumn
            place={p}
            before={
              <Show when={inside()}>
                <Heads />
              </Show>
            }
            after={
              <Show when={inside()}>
                <SaidFoot />
              </Show>
            }
          />
        }
      >
        <SaidDesk place={p} />
      </Show>
      <Show when={!inside()}>
        <Divider />
        <SaidFoot />
      </Show>
    </Column>
  )
  /** What stands open on its own: a phone has its way back in the bar, and what stands beside the log its way out. */
  const Detail = () => (
    <Page
      testTag="log-page"
      title={p.line() ? `A line from ${p.line()?.who}` : `What ${p.sentence()?.who} says`}
      subtitle={`${p.env().project} ${p.env().name}`}
    >
      <Open />
    </Page>
  )
  return (
    <Column weight={1}>
      <Show when={!phone()}>
        <Asleep place={p} />
        <Heads />
      </Show>
      {/* One tree in every room: a page that is turned keeps the lines, and the place in them. */}
      <Row weight={1} align="stretch">
        <Column weight={1}>
          <ListDetail
            weight={1}
            testTag="log-panes"
            listTitle="Log"
            showDetail={!desk() && p.view() !== 'both' && open()}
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
                  <Show when={!inside() && !(p.typing() && p.view() === 'lines')}>
                    <Heads />
                  </Show>
                </Show>
                <Show when={p.view() !== 'said'} fallback={<Said />}>
                  <Show
                    when={p.view() === 'both'}
                    fallback={
                      <Show
                        when={p.view() === 'lanes'}
                        fallback={
                          <StreamColumn
                            place={p}
                            stream={stream}
                            tight={!desk() && open() && !phone()}
                            onShort={phone() && shorts() ? () => go('said') : undefined}
                          />
                        }
                      >
                        <StreamColumn place={p} stream={stream} lanes />
                      </Show>
                    }
                  >
                    <Book place={p} stream={stream} line={<Open />} />
                  </Show>
                </Show>
              </Column>
            }
            detail={
              <Show when={!desk() && open()}>
                <Detail />
              </Show>
            }
          />
        </Column>
        {/* Until a line is picked its width is the lines' own. */}
        <Show when={desk() && open()}>
          <Divider vertical />
          <Column width={360} testTag="panel">
            <Open />
          </Column>
        </Show>
      </Row>
    </Column>
  )
}
