/**
 * The library on a computer: one table with every canvas on it. Project, Tag
 * and When lay it another way, words light the screens that have them, and a
 * canvas is gone to before it is opened.
 */

import {
  Blocks,
  Box,
  Button,
  type CanvasView,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  For,
  IconButton,
  iii,
  ListRow,
  on,
  onCleanup,
  Page,
  Row,
  Segmented,
  Show,
  Canvas as Surface,
  Text,
  TextField,
  untrack,
} from '@iii-dev/native-ui'
import { ask, canvasMenu, open } from '../actions'
import { foundLine, useFind } from '../find'
import { askIn, grows } from '../fit'
import { type BoardView, type Canvas, type Listing, readDrawing } from '../model/api'
import { BYS, type By, groupsOf, thumb } from '../model/library'
import { inside as isIn, type Region, restsAt, type Size, ZOOM_ROOM } from '../model/look'
import { boardId, canvasOf, FEW, type Plan, planOf, softIn, tableOf } from '../model/table'
import { blocksLabel, canvasLine, openBlocks, openLine, screens } from '../model/words'
import { canvas, clock, FN, hues, keep, kept, load, loadError, now, read, useNews } from '../store'
import { NoPicturesNotice, Notices, pictured, Shot } from '../ui'
import { Away, libraryLine, NotAll, Unreadable } from './library'

const LAID = 'laid'
const MANY = 200
/** What a view leaves free at each side. */
const PAD = 24

export function TablePage(props: { listing: Listing }) {
  const [by, setBy] = createSignal<By>('project')
  void kept(LAID).then((said) => BYS.includes(said as By) && setBy(said as By))
  const [text, setText] = createSignal('')
  const finding = useFind(text)
  const [picked, setPicked] = createSignal<string | null>(null)
  const [sharp, setSharp] = createSignal<ReadonlyMap<string, BoardView['files']>>(new Map())
  /** Where the surface came to rest, and how large it is, in dp. */
  const [region, setRegion] = createSignal<Region | null>(null)
  const [surface, setSurface] = createSignal<Size | null>(null, { equals: (a, b) => a?.w === b?.w && a?.h === b?.h })
  const [view, setView] = createSignal<CanvasView | null>(null, { equals: false })

  /** The pictures of the library are small: a canvas that is seen near is read whole, once for each time it changes. */
  let here = true
  onCleanup(() => {
    here = false
  })
  const asked = new Map<string, number>()
  const sharpen = async (c: Canvas) => {
    if (!here || asked.get(c.id) === c.updatedAt) return
    asked.set(c.id, c.updatedAt)
    try {
      const { boards } = readDrawing(await read(FN.get, { canvas_id: c.id }))
      if (here) setSharp((was) => new Map([...was, ...boards.map((b) => [boardId(c.id, b.id), b.files] as const)]))
    } catch {
      // It stays as it is in the library, and is asked for again when it is seen near again.
      asked.delete(c.id)
    }
  }
  createEffect(() => {
    const c = canvas(picked() ?? '')
    if (c) void sharpen(c)
  })

  const groups = createMemo(() =>
    groupsOf(props.listing.canvases, by(), {
      clock: clock(),
      now: now(),
      hues: hues(),
      projects: props.listing.projects,
    }),
  )
  const lit = createMemo(() => {
    const found = finding.found()
    if (!found) return null
    return new Map(found.canvases.flatMap((c) => c.boards.map((b) => [boardId(c.id, b.board), b.files] as const)))
  })
  /** Under a name: how many screens and when, or how many have the words. */
  const line = (c: Canvas) => {
    const found = finding.found()
    if (!found) return canvasLine(c, clock(), now())
    const n = found.canvases.find((f) => f.id === c.id)?.boards.length
    return n ? `${screens(n)} with it` : ''
  }
  /** Where each is: words looked for and a canvas gone to don't move them. */
  const [plan, setPlan] = createSignal<Plan | null>(null)
  /** The person moved it, or went to a canvas: then it stays as it is laid until all of it is seen again. */
  const isMoved = () => {
    const [at, whole] = [region(), plan()?.whole]
    if (!at || !whole) return false
    const pad = PAD / at.zoom
    const inside = { x: at.x + pad, y: at.y + pad, w: at.w - 2 * pad, h: at.h - 2 * pad, zoom: at.zoom }
    if (restsAt({ ...whole }, inside, [])) return false
    // All of it, as the surface itself shows it after two taps beside the canvases.
    const isFar = Math.min(inside.w / whole.w, inside.h / whole.h) > 1.2
    return isFar || ![...untrack(table).places.values()].every((place) => isIn(place, at))
  }
  // What it is laid for. In steps: a window being resized doesn't lay the table again at each pixel.
  const box = createMemo((was: Size | null): Size => {
    if (was && isMoved()) return was
    const [wide, high] = [iii.env.width || 1368, (iii.env.height || 844) - 196 - ZOOM_ROOM.bottom]
    // Many are laid once, from the window. A few are as large as the surface there really is lets them be.
    if (props.listing.canvases.length > FEW) {
      const [w, h] = [Math.round(wide / 100) * 100 - 2 * PAD, Math.round(high / 50) * 50]
      return was?.w === w && was.h === h ? was : { w: Math.max(200, w), h: Math.max(200, h) }
    }
    const real = surface() ?? { w: wide, h: high + 2 * PAD }
    const [w, h] = [Math.max(200, real.w - 2 * PAD), Math.max(200, real.h - 2 * PAD)]
    return was && Math.abs(w / was.w - 1) < 0.04 && Math.abs(h / was.h - 1) < 0.04 ? was : { w, h }
  }, null)
  // The times under the names come with a plan of their own: they don't draw the table twice.
  const table = createMemo(() =>
    tableOf(plan(), {
      line: (c) => untrack(() => line(c)),
      lit: lit(),
      picked: picked(),
      sharp: sharp(),
    }),
  )
  const all = () => {
    setPicked(null)
    // It may have another surface since: then it is laid for that one.
    setRegion(null)
    setView({ ...table().whole })
  }
  const goTo = (id: string) => {
    const boards = table().boards.filter((b) => canvasOf(b.id) === id)
    if (!boards.length) return
    setPicked(id)
    setView({ boards: boards.map((b) => b.id), pad: 72 })
  }
  let laid = ''
  const put = (next: Plan | null) => {
    setPlan(next)
    // Laid another way, the table is seen whole again.
    const way = `${by()} ${box().w} ${box().h}`
    if (way !== laid) setView({ ...table().whole })
    laid = way
    void (async () => {
      for (const c of softIn(next)) await sharpen(c)
    })()
  }
  createEffect(
    on([groups, box], ([mine, size]) => {
      const lay = () => planOf(mine, size, now(), grows() ? 2 : 1)
      if (props.listing.canvases.length <= MANY) return put(lay())
      // Reading them, working out where they go and drawing them are a step each: together they would be a long one.
      let timer = setTimeout(() => {
        const next = lay()
        timer = setTimeout(() => put(next))
      })
      onCleanup(() => clearTimeout(timer))
    }),
  )

  const mine = () => (picked() ? canvas(picked() as string) : undefined)
  const chosen = () =>
    picked()
      ? table()
          .boards.filter((b) => canvasOf(b.id) === picked())
          .map((b) => b.id)
      : null
  const change = (to: By) => {
    setPicked(null)
    setRegion(null)
    setBy(to)
    void keep(LAID, to)
  }
  const said = () => {
    const found = finding.found()
    return finding.error() || (found ? foundLine(found) : libraryLine(props.listing))
  }
  return (
    <Page
      title="Canvas"
      subtitle={said()}
      shortcuts={[
        { id: 'open', keys: 'enter', label: 'Open the canvas' },
        { id: 'all', keys: '0', label: 'See every canvas' },
      ]}
      onShortcut={(id) => {
        if (id === 'all') all()
        else if (picked()) open(picked() as string)
      }}
      actions={
        <Row gap={10}>
          <Segmented
            testTag="by"
            options={['Project', 'Tag', 'When']}
            selected={BYS.indexOf(by())}
            onSelect={(i) => change(BYS[i] ?? 'project')}
          />
          <TextField
            testTag="find"
            width={(iii.env.width || 1200) < 1200 ? 200 : 300}
            value={text()}
            placeholder="Words on any screen"
            leadingIcon="search"
            keyboard="search"
            imeAction="search"
            clearable
            onChange={setText}
            onSubmit={() => {
              const first = finding.found()?.canvases[0]
              if (first) goTo(first.id)
            }}
          />
          <Button testTag="new" kind="primary" icon="message-circle" onPress={() => void ask()}>
            Ask an agent
          </Button>
        </Row>
      }
    >
      <Notices stale={loadError()} disk={props.listing.diskTrouble} retry={() => void load()} />
      <NoPicturesNotice why={props.listing.noPictures} />
      <Box weight={1} contentAlign="bottomEnd">
        <Surface
          testTag="table"
          width={-1}
          height={-1}
          label={`${libraryLine(props.listing)}, laid by ${by()}`}
          boards={table().boards}
          labels={table().labels}
          selected={chosen()}
          view={view()}
          map={false}
          inset={ZOOM_ROOM}
          onRegion={(x, y, w, h, zoom) => {
            setRegion({ x, y, w, h, zoom })
            setSurface({ w: w * zoom, h: h * zoom })
          }}
          onPress={(board) => {
            if (!board) setPicked(null)
            else if (canvasOf(board) === picked()) open(canvasOf(board))
            else goTo(canvasOf(board))
          }}
          onSelect={(id) => {
            const of = /^(head|older) /.test(id) ? null : id.includes('/') ? canvasOf(id) : id
            if (of) goTo(of)
            else if (id.startsWith('head ')) goToGroup(id.slice(5))
          }}
          onLongPress={(board) => {
            const c = board && canvas(canvasOf(board))
            if (c) void canvasMenu(c, c.count, null)
          }}
          bar={
            <>
              <Column padding={[0, 8]} align="start" justify="center" testTag="picked">
                <Text role="smallStrong" maxLines={1}>
                  {mine()?.title ?? ''}
                </Text>
                <Text role="small" tone="muted" maxLines={1}>
                  {mine() ? canvasLine(mine() as Canvas, clock(), now()) : ''}
                </Text>
              </Column>
              <Button
                testTag="open"
                small
                kind="ghost"
                icon="arrow-right"
                onPress={() => picked() && open(picked() as string)}
              >
                Open
              </Button>
              <Button testTag="all" small kind="ghost" icon="layout-grid" onPress={all}>
                All canvases
              </Button>
            </>
          }
        />
        <ZoomControl onStep={(n) => setView({ by: n })} />
      </Box>
      <WhatIsNew listing={props.listing} />
    </Page>
  )

  function goToGroup(key: string): void {
    const group = groups().find((g) => g.key === key)
    if (!group) return
    const inside = new Set(group.canvases.map((c) => c.id))
    setPicked(null)
    setView({
      boards: table()
        .boards.filter((b) => inside.has(canvasOf(b.id)))
        .map((b) => b.id),
      pad: 72,
    })
  }
}

/** Closer and farther; with `zoom`, also how close it is, and the way back to all of it. */
export function ZoomControl(props: { zoom?: number; all?: string; onStep: (n: number) => void; onAll?: () => void }) {
  return (
    <Column align="end" padding={12}>
      <Card padding={[1, 4]} testTag="zoom">
        {/* As wide as it needs: a Row, too, takes the whole width of what holds it. */}
        <Row gap={2} alignSelf="center">
          <IconButton testTag="zoom-out" icon="minus" label="Smaller" onPress={() => props.onStep(1 / 1.35)} />
          <Text
            testTag="zoom-all"
            visible={props.zoom !== undefined}
            role="codeSmall"
            width={grows() ? 64 : 52}
            align="center"
            padding={[10, 0]}
            a11yLabel={props.all}
            onPress={() => props.onAll?.()}
          >
            {`${Math.round((props.zoom ?? 1) * 100)}%`}
          </Text>
          <IconButton testTag="zoom-in" icon="plus" label="Larger" onPress={() => props.onStep(1.35)} />
        </Row>
      </Card>
    </Column>
  )
}

/** The way to what was put away. */
const AWAY = 220
/** A row's own margins, its picture, and what is between that and the words. */
const BEFORE = 2 * 16 + 26 + 12

/** The table's edge: what changed since last time and what is being drawn, three at most. */
function WhatIsNew(props: { listing: Listing }) {
  const some = createMemo(() => {
    const { canvases } = props.listing
    return [...canvases.filter((c) => c.news), ...canvases.filter((c) => c.open && !c.news)].slice(0, 3)
  })
  /** What each of them has. */
  const room = () => {
    const all = (iii.env.width || 1200) - 16 - (props.listing.archived ? AWAY + 4 : 0)
    return (all - 4 * (some().length - 1)) / Math.max(1, some().length)
  }
  return (
    <Show when={some().length || props.listing.archived || props.listing.unreadable.length || props.listing.cursor}>
      <Column testTag="what-is-new">
        <Divider />
        <Unreadable listing={props.listing} />
        <NotAll listing={props.listing} />
        <Row gap={4} padding={[6, 8]} align="center">
          <For each={some()}>
            {(c) => (
              <Column weight={1}>
                <NewRow canvas={c} room={room()} />
              </Column>
            )}
          </For>
          <Show when={props.listing.archived}>
            <Column width={some().length ? AWAY : -1}>
              <Away count={props.listing.archived} />
            </Column>
          </Show>
        </Row>
      </Column>
    </Show>
  )
}

function NewRow(props: { canvas: Canvas; room: number }) {
  const news = useNews(() => props.canvas)
  const picture = pictured(() => {
    const changed = props.canvas.last?.changed.map((c) => c.board) ?? []
    const { boards } = props.canvas
    const board = boards.find((b) => changed.includes(b.id) && b.files.length) ?? boards.find((b) => b.files.length)
    return board ? [thumb(board, 26, 52)] : []
  })
  return (
    <ListRow
      testTag={`new-${props.canvas.id}`}
      title={
        news.question()
          ? askIn(news.title(), props.room - BEFORE, 2)
          : props.canvas.news
            ? news.title()
            : props.canvas.open
              ? openLine(props.canvas.open)
              : ''
      }
      titleLines={news.question() ? 2 : 1}
      a11yLabel={news.question() ? `${news.question()} ${props.canvas.title}` : undefined}
      subtitle={props.canvas.title}
      onPress={() => open(props.canvas.id)}
      leading={
        <Show
          when={props.canvas.news || !props.canvas.open}
          fallback={
            <Blocks
              label={props.canvas.open ? blocksLabel(props.canvas.open) : ''}
              size="tile"
              height={40}
              items={props.canvas.open ? openBlocks(props.canvas.open, props.canvas.boards) : []}
            />
          }
        >
          <For each={picture()}>{(one) => <Shot picture={one} radius={4} />}</For>
        </Show>
      }
    />
  )
}
