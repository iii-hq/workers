/**
 * What canvas puts on Home: the canvas that has something for the person, the
 * last ones, one to look through, and a screen that was kept there. They read
 * what the pages read (one VM, one store).
 */

import {
  type Accessor,
  Blocks,
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  defineWidget,
  For,
  Icon,
  iii,
  type JSX,
  ListRow,
  on,
  param,
  Row,
  Show,
  Spinner,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { ask, open, play, send } from './actions'
import { useDrawing } from './drawing'
import { askIn, largest, linesIn, say, takes } from './fit'
import type { BoardView, Canvas, Drawing, News, Round } from './model/api'
import { filling, forHome, homeLine, momentOf, type Said, SILENT, speaks, type Wanted, whole } from './model/home'
import { fileFor, type Picture, thumb } from './model/library'
import {
  agentName,
  blocksLabel,
  canvasLine,
  count,
  newsLine,
  openBlocks,
  openLine,
  screens,
  sendWords,
} from './model/words'
import { atHome, canvas, clock, listing, loadError, now, readHome, useCanvases, useListing, useNews } from './store'
import { Each, pictured, Shot } from './ui'

/** The widget's view once there is something to draw; before that, why not. */
function Ready(props: { when: unknown; error?: string; children: JSX.Element }) {
  return (
    <Show
      when={props.when}
      fallback={
        <Column weight={1} justify="center" align="center">
          <Show when={props.error ?? loadError()} fallback={<Spinner />}>
            <Text testTag="widget-error" role="small" tone="muted" align="center" maxLines={4}>
              {props.error ?? loadError()}
            </Text>
          </Show>
        </Column>
      }
    >
      {props.children}
    </Show>
  )
}

const Nothing = (props: { text: string }) => (
  <Column weight={1} justify="center">
    <Text testTag="widget-empty" tone="muted" align="center" maxLines={4}>
      {props.text}
    </Text>
  </Column>
)

/** Before the first canvas: how one comes. */
const NoneYet = (props: { small: boolean }) => (
  <Column weight={1} justify="center" align="center" gap={10}>
    <Text testTag="widget-empty" tone="muted" align="center" maxLines={2}>
      No canvas yet
    </Text>
    <Show when={!props.small}>
      <Button testTag="widget-ask" small icon="message-circle" onPress={() => void ask()}>
        Ask an agent
      </Button>
    </Show>
  </Column>
)

// ── What is going on ────────────────────────────────────────────────────────

export const current = defineWidget({
  title: 'What is going on',
  icon: 'layout-dashboard',
  blurb: 'What came back, what is being drawn, and the notes you have to send',
  sizes: ['S', 'M'],
  size: 'M',
  params: {
    show: param.one(
      [
        { value: 'any', label: 'All' },
        { value: 'new', label: 'New' },
        { value: 'drawing', label: 'Drawing' },
        { value: 'notes', label: 'Notes' },
      ],
      { label: 'Show', default: 'any' },
    ),
  },
  view: CurrentView,
})

function CurrentView() {
  const w = useWidget<typeof current>()
  useCanvases()
  useListing()
  const wanted = () => (w.params().show ?? 'any') as Wanted
  /** The canvas whose notes were sent from here: it is told of until they are done. */
  const [sent, setSent] = createSignal<string | null>(null)
  createEffect(
    on(
      listing,
      () => {
        const id = sent()
        const c = id === null ? undefined : canvas(id)
        if (!c || c.drafts || !(c.open || c.news)) setSent(null)
      },
      { defer: true },
    ),
  )
  const said = createMemo((): Said | null => {
    const mine = sent() === null ? undefined : canvas(sent() as string)
    if (mine) return { canvas: mine, moment: mine.drafts ? 'waiting' : momentOf(mine) }
    return speaks(listing()?.canvases ?? [], wanted())
  })
  /** What the agent asks, once it was read. */
  const [question, setQuestion] = createSignal<string | null>(null)
  const small = () => w.size() === 'S'
  const badge = () => {
    const now = said()
    const round = now?.canvas.open
    if (!now) return null
    // The header has a height of its own: there no count is ever seen in half, and the body is the news alone.
    const news = now.canvas.news
    if (now.moment === 'asks' && news && news.questions > 1 && question() !== null)
      return small() ? `1 of ${news.questions}` : `1 of ${news.questions} questions`
    if (small()) return null
    if (now.moment === 'new' && news) return whatIsNew(now.canvas, news) || null
    if (now.moment === 'drawing' && round?.steps.length)
      return `${round.steps.filter((s) => s.state === 'done').length} drawn`
    if (now.moment === 'notes') return `round ${(now.canvas.last?.round ?? 0) + (round ? 2 : 1)}`
    return null
  }
  return (
    <Widget
      testTag="current"
      title={said()?.canvas.title ?? (wanted() === 'any' ? 'Canvas' : null)}
      badge={badge()}
      open={said() ? 'canvas' : 'root'}
      openParams={said() ? { id: said()?.canvas.id ?? '' } : {}}
    >
      <Ready when={listing()}>
        <Show
          when={said()}
          fallback={listing()?.canvases.length ? <Nothing text={SILENT[wanted()]} /> : <NoneYet small={small()} />}
        >
          {(now: Accessor<Said>) => (
            <Saying said={now()} small={small()} box={w.box()} sent={sent} onSent={setSent} onQuestion={setQuestion} />
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

/** The most lines of a title: with the usual letters they fill the body. */
const LINES = 4
/** `2 screens changed`, without the canvas's name. */
const whatIsNew = (c: Canvas, news: News): string =>
  newsLine(c, news).slice(c.title.length).replace(/^\. ?/, '').replace(/\.$/, '')

function Saying(props: {
  said: Said
  small: boolean
  box: { w: number; h: number }
  sent: Accessor<string | null>
  onSent: (id: string) => void
  onQuestion: (words: string | null) => void
}) {
  const [busy, setBusy] = createSignal(false)
  const c = () => props.said.canvas
  const moment = () => props.said.moment
  const news = () => c().news as News
  const said = useNews(c)
  createEffect(() => props.onQuestion(said.question()))
  const justSent = () => props.sent() === c().id && moment() === 'waiting' && !c().open?.stuck
  const title = (): string => {
    if (moment() === 'asks' && said.question()) return askIn(said.title(), room(), LINES, 20)
    if (moment() === 'asks' || moment() === 'new') return said.title()
    if (moment() === 'notes') return `${count(c().drafts, 'note')}, not sent`
    if (justSent()) return 'Sent'
    const round = c().open
    return round ? openLine(round).replace(/ screens$/, '') : 'Nothing waits for you'
  }
  const line = (): string => {
    if (moment() === 'asks') return ''
    if (moment() === 'new') return props.small ? whatIsNew(c(), news()) : ''
    if (moment() === 'notes') {
      if (!c().agent) return props.small ? 'No agent yet' : 'No agent hears them yet'
      if (props.small) return 'Open it to send'
      return c().drafts === 1 ? 'Send it, or add others to it' : 'They go together, as one round'
    }
    if (justSent()) return 'You will see it here when it is done'
    if (moment() === 'calm') return canvasLine(c(), clock(), now())
    return props.small || moment() === 'waiting' ? agentName(c().agent) : ''
  }
  /** Beside the words, where there is room: a screen that changed, else the first one. */
  const picture = pictured(() => {
    if (props.small || !['asks', 'new', 'calm'].includes(moment())) return []
    const changed = moment() === 'calm' ? [] : (c().last?.changed ?? []).map((one) => one.board)
    const mine = c().boards.filter((b) => b.files.length)
    const of = mine.find((b) => changed.includes(b.id)) ?? mine[0]
    if (!of) return []
    const h = Math.floor(props.box.h)
    return [thumb(of, Math.floor(Math.min(props.box.w * 0.36, (of.w * h) / of.h, h * 1.5)), h)]
  })
  /** What the picture leaves for the words. */
  const room = () => props.box.w - picture().reduce((w, one) => w + one.w + 14, 0)
  const sendThem = async () => {
    if (busy()) return
    setBusy(true)
    const went = await send(c().id, agentName(c().agent), { of: c() })
    setBusy(false)
    if (went) props.onSent(c().id)
  }
  const buttons = () => !props.small && moment() === 'notes'
  /**
   * A title of one line has the other one right under it, and both are whole with letters twice as large. A longer one
   * has what that leaves, which has its height first: a phone leaves out the lines that aren't whole.
   */
  const isOne = () =>
    buttons() || (!props.small && (!!line() || moment() === 'drawing') && linesIn(room(), title(), 20, 1) === 1)
  /** The blocks, with room over them for a line of the largest letters. */
  const blocks = () => Math.max(28, Math.min(64, Math.floor(props.box.h - 4 - (20 * 24 * largest()) / 18)))
  const Title = () => (
    <Text
      testTag="current-title"
      role={moment() === 'notes' ? 'heading' : 'title'}
      size={moment() === 'notes' ? undefined : 20}
      tone={
        c().open?.stuck && moment() !== 'new' && moment() !== 'asks' && moment() !== 'notes' ? 'warning' : 'default'
      }
      maxLines={isOne() ? 1 : LINES}
      a11yLabel={(moment() === 'asks' && said.question()) || undefined}
    >
      {title()}
    </Text>
  )
  const Line = () => (
    <Text testTag="current-line" role="small" tone="muted" maxLines={1} visible={!!line()}>
      {line()}
    </Text>
  )
  return (
    <Row weight={1} gap={14} align="stretch">
      <Column weight={1} gap={4}>
        <Show
          when={buttons()}
          fallback={
            <>
              <Show when={!isOne() && (props.small || moment() !== 'drawing')} fallback={<Title />}>
                <Column weight={1}>
                  <Title />
                </Column>
              </Show>
              <Line />
            </>
          }
        >
          {/* With letters twice as large the title, the line and buttons that are small just fill it. */}
          <Column weight={1}>
            <Title />
            <Line />
          </Column>
        </Show>
        <Show when={!props.small && moment() === 'drawing' && c().open}>
          {(round: Accessor<Round>) => (
            <Column weight={1} justify="end">
              <Blocks
                testTag="current-blocks"
                label={blocksLabel(round())}
                size="tile"
                height={blocks()}
                items={openBlocks(round(), c().boards)}
              />
            </Column>
          )}
        </Show>
        <Show when={buttons()}>
          <Row gap={8}>
            <Show
              when={c().agent}
              fallback={
                <Button
                  testTag="current-choose"
                  small
                  kind="primary"
                  onPress={() => void iii.nav.push('agent', { id: c().id })}
                >
                  Choose an agent
                </Button>
              }
            >
              <Button
                testTag="current-send"
                small
                kind="primary"
                a11yLabel={`Send ${count(c().drafts, 'note')}`}
                enabled={iii.env.online}
                loading={busy()}
                onPress={() => void sendThem()}
              >
                {say(props.box.w - 8 - takes('Open', { small: true }), sendWords(c().drafts), {
                  small: true,
                  icon: busy(),
                })}
              </Button>
            </Show>
            <Button testTag="current-open" small visible={!!c().agent} onPress={() => open(c().id)}>
              Open
            </Button>
          </Row>
        </Show>
      </Column>
      <For each={picture()}>{(one) => <Shot testTag="current-shot" picture={one} radius={8} label={one.title} />}</For>
    </Row>
  )
}

// ── The last ones ───────────────────────────────────────────────────────────

const ROW = 58
const THUMB = 44

export const canvases = defineWidget({
  title: 'Canvases',
  icon: 'layout-dashboard',
  blurb: 'The last ones, and first those that have something for you',
  sizes: ['M', 'L'],
  size: 'L',
  view: CanvasesView,
})

function CanvasesView() {
  const w = useWidget<typeof canvases>()
  useCanvases()
  useListing()
  const rows = createMemo(() =>
    forHome(listing()?.canvases ?? []).slice(0, Math.max(1, Math.floor((w.box().h + 6) / ROW))),
  )
  return (
    <Widget testTag="canvases" badge={listing()?.total ? String(listing()?.total) : null}>
      <Ready when={listing()}>
        <Show when={rows().length} fallback={<NoneYet small={false} />}>
          <Column weight={1}>
            <Each each={rows()} key={(c) => c.id}>
              {(c) => (
                <>
                  <Divider visible={rows()[0]?.id !== c().id} />
                  <CanvasRow canvas={c()} />
                </>
              )}
            </Each>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

function CanvasRow(props: { canvas: Canvas }) {
  const picture = pictured(() => {
    const of = props.canvas.boards.find((b) => b.files.length)
    // One that is wider than tall is shown whole: cut to a square, nobody knows it.
    return of ? [thumb(of, THUMB, Math.round(Math.min(THUMB, (THUMB * of.h) / of.w)))] : []
  })
  return (
    <ListRow
      testTag={`home-${props.canvas.id}`}
      height={ROW - 1}
      padding={[0, 1]}
      title={props.canvas.title}
      subtitle={homeLine(props.canvas, clock(), now())}
      subtitleTone={momentOf(props.canvas) === 'asks' ? 'attention' : 'muted'}
      leading={
        <For each={picture()} fallback={<Icon name="layout-dashboard" size={18} tone="muted" />}>
          {(one) => (
            <Column width={THUMB} height={THUMB} justify="center">
              <Shot picture={one} radius={7} />
            </Column>
          )}
        </For>
      }
      onPress={() => open(props.canvas.id)}
    />
  )
}

// ── One canvas ──────────────────────────────────────────────────────────────

const BUTTONS = 44
const GAP = 10

export const look = defineWidget({
  title: 'One canvas',
  icon: 'image',
  blurb: 'The first screens of a canvas, to play or to go on to the next one',
  sizes: ['M', 'L', 'XL'],
  size: 'L',
  view: LookView,
})

function LookView() {
  const w = useWidget<typeof look>()
  useCanvases()
  useListing()
  const all = createMemo(() => (listing()?.canvases ?? []).filter((c) => c.boards.some((b) => b.files.length)))
  /** By its name, not its place: a canvas that changes goes to the front, and this stays where the person left it. */
  const [picked, setPicked] = createSignal<string | null>(null)
  const at = () =>
    Math.max(
      0,
      all().findIndex((c) => c.id === picked()),
    )
  const it = () => all()[at()]
  const tall = () => w.size() !== 'M'
  const pictures = pictured(() => {
    const box = w.box()
    return it() ? whole(it().boards, box.h - (tall() ? BUTTONS + GAP * 1.5 : 0), box.w, GAP) : []
  })
  return (
    <Widget
      testTag="look"
      title={it()?.title ?? null}
      badge={it() ? screens(it().count) : null}
      open={it() ? 'canvas' : 'root'}
      openParams={it() ? { id: it().id } : {}}
    >
      <Ready when={listing()}>
        <Show
          when={it()}
          fallback={listing()?.canvases.length ? <Nothing text="No pictures yet" /> : <NoneYet small={false} />}
        >
          <Column weight={1} justify="center">
            <Row gap={GAP} justify="center">
              <For each={pictures()}>
                {(one: Picture) => (
                  <Shot
                    testTag={`look-${one.board}`}
                    picture={one}
                    radius={12}
                    onPress={() => open(it().id, { board: one.board })}
                  />
                )}
              </For>
            </Row>
          </Column>
          <Show when={tall()}>
            <Row gap={8}>
              <Button
                testTag="look-play"
                kind="primary"
                icon="circle-play"
                weight={1}
                onPress={() => play(it().id, pictures()[0]?.board ?? it().boards[0]?.id ?? '')}
              >
                Play
              </Button>
              <Button
                testTag="look-next"
                weight={1}
                visible={all().length > 1}
                onPress={() => setPicked(all()[(at() + 1) % all().length]?.id ?? null)}
              >
                {say((w.box().w - 8) / 2, ['Next canvas', 'Next'])}
              </Button>
            </Row>
          </Show>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── A screen kept on Home ───────────────────────────────────────────────────

export const kept = defineWidget({
  title: 'A screen',
  icon: 'image',
  blurb: 'A screen you keep on Home, always as it is now',
  sizes: ['S', 'M', 'L', 'XL'],
  size: 'L',
  view: KeptView,
})

function KeptView() {
  const w = useWidget<typeof kept>()
  useCanvases()
  readHome()
  return (
    <Show
      when={atHome()}
      keyed
      fallback={
        <Widget testTag="kept" open="root">
          <Show
            when={atHome() === undefined}
            fallback={<Nothing text="Hold a screen of a canvas, and keep it on Home" />}
          >
            <Column weight={1} justify="center" align="center">
              <Spinner />
            </Column>
          </Show>
        </Widget>
      }
    >
      {(of: { canvas: string; board: string; title: string }) => {
        const { drawing, error, gone } = useDrawing(of.canvas)
        const board = () => drawing()?.boards.find((b) => b.id === of.board)
        const small = () => w.size() === 'S'
        return (
          <Widget
            testTag="kept"
            title={board()?.title ?? of.title}
            subtitle={small() ? null : (drawing()?.head.title ?? null)}
            open={gone() ? 'root' : 'canvas'}
            openParams={gone() ? {} : { id: of.canvas, ...(board() ? { board: of.board } : {}) }}
          >
            <Show when={!gone()} fallback={<Nothing text="This canvas was deleted" />}>
              <Ready when={drawing()} error={error()}>
                <Show
                  when={board()}
                  fallback={
                    <Nothing text={`It isn’t on ${(drawing() as Drawing)?.head.title ?? 'the canvas'} any more`} />
                  }
                >
                  {(b: Accessor<BoardView>) => <Hung board={b()} box={w.box()} />}
                </Show>
              </Ready>
            </Show>
          </Widget>
        )
      }}
    </Show>
  )
}

/** It fills the widget from side to side, held at its top. */
function Hung(props: { board: BoardView; box: { w: number; h: number } }) {
  const picture = pictured(() => {
    const { id, title, files } = props.board
    const size = filling(props.board, props.box)
    return [{ board: id, title, file: fileFor(files, size.w), ...size }]
  })
  return (
    <Column weight={1} justify="center">
      <For each={picture()}>{(one) => <Shot testTag="kept-shot" picture={one} radius={10} />}</For>
    </Column>
  )
}
