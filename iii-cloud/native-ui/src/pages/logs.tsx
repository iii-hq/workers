/** The log of an environment: what it says, once each, then every line of it. */

import {
  type Accessor,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  type Hue,
  IconButton,
  iii,
  type JsonObject,
  ListDetail,
  Page,
  Row,
  Segmented,
  Show,
  Spacer,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { type Env, num } from '../model/api'
import type { Sentence } from '../model/logs'
import type { LogLine } from '../model/logs-lines'
import { isLive, type Window } from '../model/logs-read'
import { wentLive } from '../model/versions'
import { SECOND } from '../model/words'
import { now, useWorld, type World } from '../store'
import { Tree } from '../ui/envrow'
import { Gate } from '../ui/gate'
import { Book } from '../ui/logbook'
import { LineView, lineOf } from '../ui/logline'
import { KEYS, type Stream, StreamColumn, useStream } from '../ui/loglines'
import { type LogPlace, useLogPlace, type View, worst } from '../ui/logplace'
import { Asleep, HandAll, SaidColumn, SaidDesk, SentenceSteps, SentenceView, WindowPick } from '../ui/logsaid'
import { huesOf, room, Silence } from '../ui/parts'

export function LogsPage(props: { params: JsonObject }) {
  const [id, setId] = createSignal(String(props.params.id ?? ''))
  const world = useWorld(() => [id()])
  const hue = createMemo(() => huesOf(world.projects()))
  const env = createMemo(() => world.env(id()))
  const [searching, setSearching] = createSignal(false)
  const [from, to] = [num(props.params.from), num(props.params.to)]
  const version = typeof props.params.deployment === 'string' ? props.params.deployment : null
  const window: Window = from !== null && to !== null && from < to ? { from, to } : { hours: 3 }
  const [place, setPlace] = createSignal<LogPlace | null>(null)
  let stream: Stream | undefined
  return (
    <Page
      testTag="logs"
      title={env()?.project ?? 'iii cloud'}
      subtitle={env() ? `${env()?.name} log` : null}
      shortcuts={place()?.view() === 'lines' || place()?.view() === 'lanes' ? KEYS : []}
      onShortcut={(key) => stream?.key(key)}
      actions={
        <Show when={place()}>
          <IconButton
            testTag="search"
            icon="search"
            label="Search the log"
            active={searching() || !!place()?.filter().search}
            onPress={() => {
              if (searching()) place()?.ask({ search: '' })
              setSearching((on) => !on)
            }}
          />
        </Show>
      }
      top={
        <Column>
          <Silence world={world} />
          <Show when={searching() && place()}>{(p: Accessor<LogPlace>) => <SearchField place={p()} />}</Show>
        </Column>
      }
    >
      <Gate world={world}>
        <Show
          when={env()}
          fallback={
            <EmptyState
              testTag="gone"
              icon="box"
              title="It isn’t here any more"
              description="This environment was deleted, or you can’t open it."
            />
          }
        >
          {(e: Accessor<Env>) => (
            <Row weight={1} align="stretch">
              <Show when={room() === 'desk' && iii.env.width >= 1280}>
                <Tree
                  world={world}
                  hue={hue()}
                  selected={id()}
                  onSelect={(next) => {
                    place()?.setOpen(null)
                    place()?.setLine(null)
                    place()?.ask({ worker: null, version: null })
                    setId(next)
                  }}
                />
                <Divider vertical />
              </Show>
              {/* A desktop loses the height of a list and its answer that stand right in a row. */}
              <Column weight={1}>
                <Log
                  world={world}
                  env={e}
                  hue={() => hue()(e().projectId)}
                  window={window}
                  // The log of a version is read from its first word; any other opens on what it says.
                  view={props.params.view === 'lines' || version ? 'lines' : 'said'}
                  version={version}
                  onPlace={(p, s) => {
                    stream = s
                    setPlace(p)
                  }}
                />
              </Column>
            </Row>
          )}
        </Show>
      </Gate>
    </Page>
  )
}

/** Words are asked for once the person stops typing. */
function SearchField(props: { place: LogPlace }) {
  const [text, setText] = createSignal(props.place.filter().search)
  let soon: ReturnType<typeof setTimeout> | undefined
  const ask = (words: string) => {
    clearTimeout(soon)
    props.place.ask({ search: words.trim() })
  }
  return (
    <Column padding={[4, 16, 8, 16]}>
      <TextField
        testTag="search-field"
        value={text()}
        placeholder="Words, or a request’s id"
        leadingIcon="search"
        clearable
        autofocus
        autocorrect={false}
        imeAction="search"
        onChange={(words) => {
          setText(words)
          clearTimeout(soon)
          soon = setTimeout(() => ask(words), 500)
        }}
        onSubmit={ask}
      />
    </Column>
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
  const Views = () => (
    <Row gap={10} align="center" padding={[8, 16, 4, 16]} visible={views().length > 1 || p.view() === 'lines'}>
      <Show when={views().length > 1} fallback={<Spacer weight={1} />}>
        <Segmented
          testTag="view"
          compact
          weight={1}
          options={views().map((v) => v.name)}
          selected={views().findIndex((v) => v.id === p.view())}
          onSelect={(i: number) => {
            p.setLine(null)
            p.setOpen(null)
            p.setView(views()[i]?.id ?? 'lines')
          }}
        />
      </Show>
      {/* Beside an answer a foldable has no room for both. */}
      <Show when={(p.view() === 'lines' && !(room() === 'fold' && p.line())) || p.view() === 'lanes'}>
        <WindowPick place={p} />
      </Show>
    </Row>
  )
  return (
    <Show
      when={room() === 'desk'}
      fallback={
        <ListDetail
          listTitle="Log"
          showDetail={p.view() !== 'both' && !!(p.line() || p.sentence())}
          listFill
          onDismiss={() => {
            // From a line of a sentence back to the sentence.
            if (p.line()) p.setLine(null)
            else p.setOpen(null)
          }}
          list={
            <Column weight={1}>
              <Asleep place={p} />
              <Views />
              <Show when={p.view() !== 'said'} fallback={<SaidColumn place={p} />}>
                <Show when={p.view() === 'both'} fallback={<StreamColumn place={p} stream={stream} />}>
                  <Book place={p} stream={stream} line={<Open />} />
                </Show>
              </Show>
              <Show when={p.view() === 'said' && p.world.canHand() && worst(p.shown()).length}>
                <Divider />
                <Row padding={[12, 16]}>
                  <HandAll place={p} weight={1} />
                </Row>
              </Show>
            </Column>
          }
          detail={<Open />}
        />
      }
    >
      <Row weight={1} align="stretch">
        <Column weight={1}>
          <Asleep place={p} />
          <Views />
          <Show when={p.view() !== 'said'} fallback={<SaidDesk place={p} />}>
            <Show when={p.view() === 'lanes'} fallback={<StreamColumn place={p} stream={stream} />}>
              <StreamColumn place={p} stream={stream} lanes />
            </Show>
          </Show>
        </Column>
        <Divider vertical />
        <Column width={360} testTag="panel">
          <Show
            when={p.line() || p.sentence()}
            fallback={
              <Column weight={1} padding={20} gap={12}>
                <Text tone="muted">
                  {p.view() !== 'said' ? 'Pick a line to see what is around it.' : 'Pick a sentence to read its lines.'}
                </Text>
                <Show when={p.view() === 'said'}>
                  <HandAll place={p} />
                </Show>
              </Column>
            }
          >
            <Open />
          </Show>
        </Column>
      </Row>
    </Show>
  )
}
/** `in`: the only layout with room for it. */
const VIEWS: readonly { id: View; name: string; in?: 'fold' | 'desk' }[] = [
  { id: 'said', name: 'In short' },
  { id: 'lines', name: 'Every line' },
  { id: 'lanes', name: 'Side by side', in: 'desk' },
  { id: 'both', name: 'Two versions', in: 'fold' },
]
