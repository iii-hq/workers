/** The library on an open fold or a tablet: the canvases by project, and the one picked beside them. */

import {
  Badge,
  type Board,
  Button,
  Column,
  createMemo,
  createSignal,
  Divider,
  IconButton,
  Page,
  Row,
  Show,
  Canvas as Surface,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { ask, canvasMenu, open, play } from '../actions'
import { useDrawing } from '../drawing'
import { foundLine, useFind } from '../find'
import type { Canvas, Listing, SmallBoard } from '../model/api'
import { groupsOf, tight } from '../model/library'
import { agentLine, canvasLine, screens } from '../model/words'
import { CanvasList, useCanvasRows, useFoundRows } from '../rows'
import { canvas, clock, hues, load, loadError, now } from '../store'
import { NoPicturesNotice, Notices } from '../ui'
import { AgentRow, Away, libraryLine, NotAll, Unreadable } from './library'

const LIST = 300
/** Between the screens of the canvas picked, seen small. */
const BETWEEN = 36

export function PairPage(props: { listing: Listing }) {
  const [text, setText] = createSignal('')
  const finding = useFind(text)
  const [chosen, setChosen] = createSignal<{ id: string; board: string | null } | null>(null)
  const groups = createMemo(() =>
    groupsOf(props.listing.canvases, 'project', {
      clock: clock(),
      now: now(),
      hues: hues(),
      projects: props.listing.projects,
    }),
  )
  /** The one picked, while it is there; else the one that says something new, else the last that changed. */
  const picked = createMemo(() => {
    const mine = chosen()
    if (mine && canvas(mine.id)) return mine
    const first = props.listing.canvases.find((c) => c.news) ?? props.listing.canvases[0]
    return { id: first.id, board: null }
  })
  const pickedId = createMemo(() => picked().id)
  /** The projects whose older canvases are listed too. */
  const [opened, setOpened] = createSignal<ReadonlySet<string>>(new Set())
  const rows = useCanvasRows(groups, pickedId, opened)
  const hits = useFoundRows(finding.found, () => `${picked().id}/${picked().board}`)
  const pick = (id: string, board: string | null) => setChosen({ id, board })
  const lit = createMemo(() => {
    const found = finding.found()
    return found ? new Set(found.canvases.find((c) => c.id === pickedId())?.boards.map((b) => b.board)) : null
  })
  return (
    <Page topBar={false}>
      <Row weight={1} align="stretch">
        <Column width={LIST}>
          <Row padding={[10, 8, 8, 16]}>
            <Column weight={1}>
              <Text role="heading">Canvas</Text>
              <Text role="small" tone="muted" maxLines={1}>
                {libraryLine(props.listing)}
              </Text>
            </Column>
            <IconButton testTag="new" icon="plus" label="Ask an agent for a canvas" onPress={() => void ask()} />
          </Row>
          <TextField
            testTag="find"
            padding={[0, 16, 6, 16]}
            value={text()}
            placeholder="Words on any screen"
            leadingIcon="search"
            keyboard="search"
            imeAction="search"
            clearable
            onChange={setText}
          />
          <Notices stale={loadError()} disk={props.listing.diskTrouble} retry={() => void load()} />
          <NoPicturesNotice why={props.listing.noPictures} />
          <Show
            when={finding.found() || finding.error()}
            fallback={
              <CanvasList
                testTag="canvases"
                source={rows}
                onPick={pick}
                onMore={(group) => setOpened((all) => new Set([...all, group]))}
                onMenu={(id) => {
                  const c = canvas(id)
                  if (c) void canvasMenu(c, c.count, null)
                }}
                onRefresh={() => void load()}
                footer={
                  <Column>
                    <NotAll listing={props.listing} />
                    <Show when={props.listing.archived}>
                      <Away count={props.listing.archived} />
                    </Show>
                    <Unreadable listing={props.listing} />
                  </Column>
                }
              />
            }
          >
            <Text testTag="found" role="small" tone={finding.error() ? 'danger' : 'muted'} padding={[10, 16, 4, 16]}>
              {finding.error() || foundLine(finding.found() ?? { canvases: [], count: 0, more: false })}
            </Text>
            <CanvasList testTag="hits" source={hits} onPick={pick} />
          </Show>
        </Column>
        <Divider vertical />
        <Column weight={1}>
          <Show when={pickedId()} keyed>
            {(id) => <Beside id={id} lit={lit()} />}
          </Show>
        </Column>
      </Row>
    </Page>
  )
}

/** The canvas picked: its screens as they lie, who hears its notes, and the way in. */
function Beside(props: { id: string; lit: ReadonlySet<string> | null }) {
  const { drawing } = useDrawing(props.id)
  const row = () => canvas(props.id)
  const boards = createMemo(() => {
    const of: readonly (SmallBoard & Pick<Board, 'state'>)[] | undefined =
      drawing()?.boards.map((b) => ({ ...b, drawn: b.state !== 'planned' })) ??
      row()?.boards.map((b) => ({ ...b, state: b.drawn ? 'ready' : 'planned' }))
    return tight(of ?? [], BETWEEN).map((b) => ({
      id: b.id,
      x: b.x,
      y: b.y,
      w: b.w,
      h: b.h,
      a11y: b.title,
      ...(props.lit && !props.lit.has(b.id) ? { state: 'planned' as const } : { state: b.state, files: b.files }),
    }))
  })
  const line = (c: Canvas) => [c.project, canvasLine(c, clock(), now())].filter(Boolean).join(' · ')
  const first = () => drawing()?.boards.find((b) => b.live && b.page && b.state === 'ready')
  return (
    <Show when={row()}>
      {(c) => (
        <Column weight={1}>
          <Row align="start" padding={[22, 12, 0, 24]}>
            <Column gap={6} weight={1}>
              <Text testTag="title" role="display" maxLines={3} onPress={() => open(props.id)}>
                {c().title}
              </Text>
              <Text tone="muted">{line(c())}</Text>
            </Column>
            <IconButton
              testTag="more"
              icon="ellipsis"
              label="More for this canvas"
              onPress={() => void canvasMenu(c(), c().count, null)}
            />
          </Row>
          <Show when={c().tags.length}>
            <Row gap={8} wrap padding={[10, 24, 0, 24]} testTag="tags">
              {c()
                .tags.slice(0, 8)
                .map((tag) => (
                  <Badge text={tag} />
                ))}
            </Row>
          </Show>
          <Column weight={1} padding={[20, 24]}>
            <Show
              when={boards().length}
              fallback={
                <Text tone="muted" align="center" padding={48}>
                  No screens yet. Its agent plans and draws them.
                </Text>
              }
            >
              <Surface
                testTag="beside"
                weight={1}
                mode="still"
                label={`${c().title}, ${screens(c().count)}`}
                boards={boards()}
                view={{ all: true, pad: 0 }}
                onPress={(board) => open(props.id, board ? { board } : {})}
              />
            </Show>
          </Column>
          <AgentRow canvas={c()} inset={10} line={agentLine(c().agent, c().open?.status === 'drawing')} />
          <Row gap={10} padding={[8, 24, 24, 24]}>
            <Button
              testTag="play"
              icon="circle-play"
              width={170}
              visible={!!first()}
              onPress={() => play(props.id, first()?.id ?? '')}
            >
              Play
            </Button>
            <Button testTag="open" kind="primary" weight={1} onPress={() => open(props.id)}>
              Open
            </Button>
          </Row>
        </Column>
      )}
    </Show>
  )
}
