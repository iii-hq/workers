/** The log of an environment: what it says, once each, then every line of it. */

import {
  type Accessor,
  Column,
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
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { type Env, num } from '../model/api'
import type { Sentence } from '../model/logs'
import type { Window } from '../model/logs-read'
import { useWorld, type World } from '../store'
import { Gate } from '../ui/gate'
import { type LogPlace, useLogPlace, type View, worst } from '../ui/logplace'
import { Asleep, HandAll, SaidColumn, SaidDesk, SentenceSteps, SentenceView } from '../ui/logsaid'
import { huesOf, room, Silence } from '../ui/parts'
import { Tree } from './env'

export function LogsPage(props: { params: JsonObject }) {
  const [id, setId] = createSignal(String(props.params.id ?? ''))
  const world = useWorld(() => [id()])
  const hue = createMemo(() => huesOf(world.projects()))
  const env = createMemo(() => world.env(id()))
  const [searching, setSearching] = createSignal(false)
  const [from, to] = [num(props.params.from), num(props.params.to)]
  const window: Window = from !== null && to !== null && from < to ? { from, to } : { hours: 3 }
  const [place, setPlace] = createSignal<LogPlace | null>(null)
  return (
    <Page
      testTag="logs"
      title={env()?.project ?? 'iii cloud'}
      subtitle={env() ? `${env()?.name} log` : null}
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
                    place()?.ask({ worker: null })
                    setId(next)
                  }}
                />
                <Divider vertical />
              </Show>
              <Log
                world={world}
                env={e}
                hue={() => hue()(e().projectId)}
                window={window}
                view="said"
                onPlace={setPlace}
              />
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
  onPlace: (place: LogPlace) => void
}) {
  const p = useLogPlace(
    props.world,
    props.env,
    props.hue,
    { window: props.window, view: props.view },
    () => room() === 'desk',
  )
  props.onPlace(p)
  const Open = () => (
    <Show when={p.sentence()}>
      {(s: Accessor<Sentence>) => (
        <Column weight={1}>
          <SentenceView place={p} sentence={s} onLine={() => undefined} />
          <Divider />
          <SentenceSteps place={p} sentence={s} onLines={() => undefined} />
        </Column>
      )}
    </Show>
  )
  return (
    <Show
      when={room() === 'desk'}
      fallback={
        <ListDetail
          listTitle="Log"
          showDetail={!!p.sentence()}
          listFill
          onDismiss={() => p.setOpen(null)}
          list={
            <Column weight={1}>
              <Asleep place={p} />
              <SaidColumn place={p} />
              <Show when={p.world.canHand() && worst(p.shown()).length}>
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
          <SaidDesk place={p} />
        </Column>
        <Divider vertical />
        <Column width={360} testTag="panel">
          <Show
            when={p.sentence()}
            fallback={
              <Column weight={1} padding={20} gap={12}>
                <Text tone="muted">Pick a sentence to read its lines.</Text>
                <HandAll place={p} />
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
