/**
 * A screen as it will be used: it fills a phone, it takes any width in a wide
 * window, and on a table, with the phone half open, it is above the fold with
 * the notes under it. It is one view all along, so that opening the phone or
 * putting it down never begins the page again.
 */

import {
  type Accessor,
  Box,
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  type HostFile,
  HtmlView,
  IconButton,
  iii,
  type JsonObject,
  on,
  onCleanup,
  Page,
  Row,
  Segmented,
  Show,
  Text,
  usePage,
} from '@iii-dev/native-ui'
import { useDrawing } from '../drawing'
import type { BoardView } from '../model/api'
import { fileFor } from '../model/library'
import { bends, drawnSize, radiusFor, type Size, STOPS, shownAt, stopAt } from '../model/play'
import { toast } from '../store'
import { Tabletop } from '../tabletop'
import { isRoomy, isWide, Waiting } from '../ui'

/** What plays: the page as it was when it began, whatever is drawn meanwhile. */
interface Playing {
  board: string
  title: string
  /** Under it, where it stands alone. */
  name: string
  run: number
  version: string | null
  src: HostFile
  cover: HostFile | null
  drawn: Size
}

/** Over a phone's width a screen isn't a phone's, and a phone shows all of its width. */
const PHONE = 520
const WIDTHS = { min: 320, max: 1440 }

export function PlayPage(props: { params: JsonObject }) {
  const id = typeof props.params.id === 'string' ? props.params.id : ''
  const page = usePage()
  const canvas = useDrawing(id)
  const [start, setStart] = createSignal(typeof props.params.board === 'string' ? props.params.board : '')
  const [at, setAt] = createSignal(start())
  const [run, setRun] = createSignal(1)
  /** The size the person chose; null: as the screen was drawn. */
  const [size, setSize] = createSignal<Size | null>(null)
  const [frame, setFrame] = createSignal<(Size & { scale: number }) | null>(null)
  const [bare, setBare] = createSignal(false)

  const boards = (): readonly BoardView[] => canvas.drawing()?.boards ?? []
  const board = (of: string) => boards().find((b) => b.id === of)
  const now = createMemo((was: Playing | null): Playing | null => {
    const [of, n] = [at(), run()]
    if (was?.board === of && was.run === n) return was
    const b = board(of)
    if (!b?.page) return was
    return {
      board: of,
      title: b.title,
      name: b.name,
      run: n,
      version: b.version,
      src: b.page,
      cover: fileFor(b.files, b.w) ?? null,
      drawn: drawnSize(b),
    }
  }, null)

  const play = (of: string) => {
    setStart(of)
    setAt(of)
    setRun((n) => n + 1)
  }
  const again = () => play(start())
  const link = (href: string) => {
    const to = board(now()?.board ?? '')?.links.find((l) => l.href === href)?.board
    if (!to) return toast('That goes to no screen of this canvas', 'info')
    const next = board(to)
    if (!next?.page)
      return toast(`${next?.name ?? 'It'} ${next?.live ? 'isn’t drawn yet' : 'is only a picture'}`, 'info')
    setAt(to)
  }
  /** Back to the surface, with the next tap on this screen for a note. */
  const note = () => {
    const of = now()?.board ?? null
    if (props.params.over === true) page.pop({ note: of })
    else page.replace('canvas', { id, board: of, note: true })
  }

  // Drawn again while it plays: it goes on, and the person says when.
  let here = true
  onCleanup(() => {
    here = false
  })
  createEffect(
    on(
      () => board(now()?.board ?? '')?.version ?? null,
      async (version) => {
        const playing = now()
        if (!version || !playing || version === playing.version || board(playing.board)?.state !== 'ready') return
        const go = await iii.ui.toast(`${playing.name} was drawn again`, { kind: 'info', action: 'Start again' })
        if (go && here && now() === playing) again()
      },
    ),
  )

  /** On a table: how far down the screen bends, and how tall the bend is. */
  const bend = () => (iii.env.posture === 'tabletop' ? iii.env.hinge : null)
  const wide = () => isWide() && !bend()
  const shown = () => size() ?? now()?.drawn ?? STOPS[0]
  /** What was seen of it before says nothing of the new size. */
  const take = (to: Size | null) => {
    const [was, next] = [shown(), to ?? now()?.drawn ?? STOPS[0]]
    // The size it has already changes nothing, and nothing would be said of it again.
    if (next.w !== was.w || next.h !== was.h) setFrame(null)
    setSize(to)
  }
  const laidOut = () => {
    const of = now()
    if (!of) return null
    // Over the fold a phone's screen takes the whole width; one that is wider than it keeps its own.
    if (bend()) return of.drawn.w > (iii.env.width || 882) ? { w: of.drawn.w } : null
    if (isWide()) return { ...shown(), radius: radiusFor(shown().w) }
    return of.drawn.w > PHONE ? { w: of.drawn.w } : null
  }
  const act = (what: string) => {
    const stop = STOPS[Number(what)]
    if (stop) return void (wide() && take({ w: stop.w, h: stop.h }))
    if (what === 'again') again()
    else if (what === 'note' && !bend()) note()
  }

  return (
    <Show
      when={now()}
      fallback={
        <Page title="Play">
          <Show
            when={canvas.drawing() || canvas.gone()}
            fallback={<Waiting what="this screen" error={canvas.error()} retry={() => void canvas.reload()} />}
          >
            <EmptyState
              testTag="cant-play"
              icon="circle-play"
              title="This screen can’t be played"
              description={
                board(at())
                  ? board(at())?.live
                    ? 'It isn’t drawn yet.'
                    : 'It is a picture. Only a page can be used.'
                  : 'It is no longer on the canvas.'
              }
              actions={<Button onPress={() => page.pop()}>Go back</Button>}
            />
          </Show>
        </Page>
      }
    >
      {(of: Accessor<Playing>) => (
        <Page
          title={of().title}
          topBar={wide()}
          shortcuts={SHORTCUTS}
          onShortcut={act}
          actions={
            <Show when={wide()}>
              <Row gap={8}>
                <Button testTag="replay" icon="rotate-ccw" keys="r" onPress={again}>
                  Start again
                </Button>
                <Button testTag="write" icon="message-square-plus" keys="n" onPress={note}>
                  Note
                </Button>
              </Row>
            </Show>
          }
        >
          <Box
            weight={bend() ? 0 : 1}
            height={bend()?.at}
            contentAlign="topCenter"
            padding={wide() ? [16, 0] : 0}
            testTag="stage"
          >
            <Show when={of().run} keyed>
              {(_run: number) => (
                <HtmlView
                  testTag="page"
                  width={-1}
                  height={-1}
                  label={of().title}
                  src={of().src}
                  cover={of().cover ?? undefined}
                  page={laidOut()}
                  resize={
                    wide()
                      ? {
                          min: Math.min(WIDTHS.min, of().drawn.w),
                          max: Math.max(WIDTHS.max, of().drawn.w),
                          stops: STOPS,
                        }
                      : null
                  }
                  fold={wide() && bends(shown().w)}
                  onLink={link}
                  onFrame={(w, h, scale) => setFrame({ w, h, scale })}
                  onEnd={(w, h) => setSize({ w, h })}
                />
              )}
            </Show>
            <Show when={!isWide() && !bend()}>
              <Pill bare={bare()} onBare={setBare} onStop={() => page.pop()} onAgain={again} onNote={note} />
            </Show>
          </Box>
          <Show when={bend()}>
            {(fold: Accessor<{ at: number; size: number }>) => (
              <>
                <Column height={Math.max(fold().size, 1)} />
                <Tabletop
                  id={id}
                  canvas={canvas}
                  board={of().board}
                  name={of().name}
                  onPlay={play}
                  onStop={() => page.pop()}
                />
              </>
            )}
          </Show>
          <Show when={wide()}>
            <Widths drawn={of().drawn} shown={shown()} frame={frame()} onSize={take} />
          </Show>
        </Page>
      )}
    </Show>
  )
}

const SHORTCUTS = [
  { id: 'again', keys: 'r', label: 'Start again' },
  { id: 'note', keys: 'n', label: 'Note on this screen' },
  ...STOPS.map((stop, i) => ({ id: String(i), keys: String(i + 1), label: `${stop.label} width` })),
]

/** What a phone has over the page: four buttons, or only the way back to them. */
function Pill(props: {
  bare: boolean
  onBare: (bare: boolean) => void
  onStop: () => void
  onAgain: () => void
  onNote: () => void
}) {
  return (
    <Column testTag="over-page" align="center" padding={[props.bare ? 0 : 12, 0, 0, 0]}>
      <Show
        when={!props.bare}
        fallback={
          <Card padding={2}>
            <IconButton
              testTag="show"
              icon="chevron-down"
              size={28}
              label="Show the buttons"
              onPress={() => props.onBare(false)}
            />
          </Card>
        }
      >
        <Card testTag="pill" padding={3}>
          <Row gap={2} alignSelf="center">
            <IconButton
              testTag="stop"
              icon="x"
              size={48}
              tone="default"
              label="Stop playing"
              onPress={() => props.onStop()}
            />
            <IconButton
              testTag="replay"
              icon="rotate-ccw"
              size={48}
              tone="default"
              label="Start again"
              onPress={() => props.onAgain()}
            />
            <IconButton
              testTag="write"
              icon="message-square-plus"
              size={48}
              tone="default"
              label="Note on this screen"
              onPress={() => props.onNote()}
            />
            <IconButton
              testTag="hide"
              icon="chevron-up"
              size={48}
              tone="default"
              label="Hide these buttons"
              onPress={() => props.onBare(true)}
            />
          </Row>
        </Card>
      </Show>
    </Column>
  )
}

/** Under the page: how large it is, the usual widths, and how much of its size is seen. */
function Widths(props: {
  drawn: Size
  shown: Size
  frame: (Size & { scale: number }) | null
  onSize: (size: Size | null) => void
}) {
  const w = () => props.frame?.w ?? props.shown.w
  const own = () => stopAt(props.drawn.w) < 0
  /** The width at which the person said that it is theirs to change, with the handles. */
  const [hand, setHand] = createSignal<number | null>(null)
  const options = () => [...(own() ? ['As drawn'] : []), ...STOPS.map((s) => s.label), 'By hand']
  const selected = () => {
    const last = options().length - 1
    if (hand() === w()) return last
    if (own() && w() === props.drawn.w) return 0
    const stop = stopAt(w())
    return stop < 0 ? last : stop + (own() ? 1 : 0)
  }
  const choose = (i: number) => {
    setHand(i === options().length - 1 ? w() : null)
    const stop = STOPS[i - (own() ? 1 : 0)]
    if (stop) props.onSize({ w: stop.w, h: stop.h })
    else if (own() && i === 0) props.onSize(null)
  }
  const side = () => (isRoomy() ? 160 : 96)
  return (
    <>
      <Divider />
      <Row height={72} gap={16} padding={[0, 20]} justify="spaceBetween">
        <Text testTag="size" role="code" tone="muted" width={side()} maxLines={1}>
          {`${Math.round(w())} × ${Math.round(props.frame?.h ?? props.shown.h)}`}
        </Text>
        <Segmented
          testTag="widths"
          width={isRoomy() ? (options().length > 4 ? 600 : 520) : undefined}
          weight={isRoomy() ? 0 : 1}
          options={options()}
          selected={selected()}
          onSelect={choose}
        />
        <Text testTag="scale" role="small" tone="muted" width={side()} align="end" maxLines={1}>
          {props.frame ? shownAt(props.frame.scale) : ''}
        </Text>
      </Row>
    </>
  )
}
