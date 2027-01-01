/** The pieces the pages share. */

import {
  type Accessor,
  Button,
  Card,
  Column,
  type Component,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  IconButton,
  Image,
  iii,
  type JSX,
  type JsonObject,
  onCleanup,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusPanel,
  Text,
} from '@iii-dev/native-ui'
import { ask } from './actions'
import { grows, largest, type Place, pageTall } from './fit'
import type { NoPictures } from './model/api'
import { wordsWidth } from './model/letters'
import type { Picture } from './model/library'
import {
  installPictures,
  isPutAway,
  LONG,
  OnScreen,
  pictures,
  putAway,
  readSide,
  useCanvases,
  usePictures,
  usePlace,
  waitingFor,
} from './store'

/** A page of the app: it follows the worker, and what is in it knows when another page covers it. */
export const screen = (View: Component<{ params: JsonObject }>) => (props: { params: JsonObject }) => {
  useCanvases()
  readSide()
  // Each page learns it: the next one may come with the keyboard open.
  createEffect(pageTall)
  return (
    <OnScreen.Provider value={usePlace(props.params.alone === true)}>
      <View params={props.params} />
    </OnScreen.Provider>
  )
}

export const isWide = (): boolean => iii.env.windowClass === 'wide'
/** Room for the whole table, or for a surface with its notes beside it at their full width. */
export const isRoomy = (): boolean => isWide() && (iii.env.width || 1200) >= 1000
/** Wide, and what stands beside the canvas is narrow: a fold, or a small window. */
export const isTight = (): boolean => isWide() && !isRoomy()

/** Puts away what stands beside a drawing, so that the drawing has its room, and brings it back. */
export const SideButton = (props: { what: string; visible?: boolean }) => (
  <IconButton
    testTag="put-away"
    icon={isPutAway() ? 'panel-right' : 'panel-right-close'}
    label={`${isPutAway() ? 'Show' : 'Hide'} ${props.what}`}
    visible={props.visible}
    onPress={() => putAway(!isPutAway())}
  />
)

/**
 * What stays of it over the drawing: what waits there for the person. A tap brings it back. No taller than the zoom at
 * the other end of the line, and words that are too long for `room` end there.
 */
export const Told = (props: {
  words: string
  room: number
  asks?: boolean
  children?: JSX.Element
  onPress?: () => void
}) => (
  <Card
    testTag="told"
    padding={[1, 12]}
    tone={props.asks ? 'attention' : undefined}
    a11yLabel={`${props.words}${/[.?!…]$/.test(props.words) ? '' : '.'} Show it`}
    onPress={() => {
      putAway(false)
      props.onPress?.()
    }}
  >
    <Row gap={8} alignSelf="start">
      <Text
        testTag="told-words"
        role="smallStrong"
        maxLines={1}
        padding={[10, 0]}
        width={wordsWidth(props.words, 12) * largest() > props.room ? props.room : undefined}
      >
        {props.words}
      </Text>
      {props.children}
    </Row>
  </Card>
)

/** A row's own room is 14 dp: on a page its words begin where all the others do. */
export const ROW: [number, number] = [0, 16]
/** The same in a sheet or a panel, which has its own margin: none at all would be the row's own again. */
export const FLUSH: [number, number] = [0, 1]

/** Pull to refresh: the circle turns while `again` reads, and stops when it answers or fails. */
export function usePull(again: () => Promise<unknown>) {
  const [refreshing, setRefreshing] = createSignal(false)
  return {
    get refreshing() {
      return refreshing()
    },
    onRefresh: () => {
      setRefreshing(true)
      const over = () => setRefreshing(false)
      void again().then(over, over)
    },
  }
}

/**
 * What stands under the screens on a phone: what it is about, the words, and their buttons, which always have their
 * room. A Scroll has a height or a share of what is left: with neither, on an iPhone, it takes all the room there is.
 * Its three parts are the page's own, so that the words can share the page with the screens, and what one writes in
 * isn't made again when they do.
 */
export function Under(props: {
  top?: () => JSX.Element
  words?: () => JSX.Element
  /** How the words stand: `placeOf`. */
  place?: Place
  /** Of whom the words are: other ones are read from their beginning. */
  of?: string
  /** Its first line has the button that puts it away, which has its own room above and below. */
  closes?: boolean
  children?: JSX.Element
}) {
  const above = () => (props.closes ? 2 : props.top ? 10 : 12)
  return (
    <>
      <Divider />
      <Show when={props.top}>
        <Column testTag="under-top" gap={props.closes ? 2 : 10} padding={[props.closes ? 2 : 12, 16, 0, 16]}>
          {props.top?.()}
        </Column>
      </Show>
      <Show when={props.words}>
        <Show
          when={props.place?.height || props.place?.weight}
          fallback={
            <Column testTag="under-words" padding={[above(), 16, 0, 16]}>
              {props.words?.()}
            </Column>
          }
        >
          <Column height={above()} />
          <Show when={props.of ?? 'all'} keyed>
            {(_of) => (
              <Scroll
                testTag="under-words"
                height={props.place?.height}
                weight={props.place?.weight ?? 0}
                padding={[0, 16]}
              >
                {props.words?.()}
              </Scroll>
            )}
          </Show>
        </Show>
      </Show>
      <Column testTag="panel" gap={10} padding={[props.top || props.words ? 10 : 12, 16, 16, 16]}>
        {props.children}
      </Column>
    </>
  )
}

/**
 * What lies over a surface, so wide (`over`), and keeps its touches. On a phone and a tablet a finger goes through a card
 * to the surface under it wherever nothing in the card listens: a drag there moved the canvas. A Scroll listens, also
 * with nothing to scroll, and no screen reader takes it for a button. This one scrolls sideways: it is as tall as what
 * is in it, and keeps that to what is left, where one that scrolls down takes all the height there is on an iPhone and
 * gives all the height it wants on Android. A computer keeps what is on a card to the card.
 */
export const Keeps = (props: { over?: number; children: JSX.Element }) => (
  <Show when={props.over && grows()} fallback={props.children}>
    <Scroll axis="horizontal">{props.children}</Scroll>
  </Show>
)
/** As tall as what is in it, or `height`: then it scrolls, and what is of another begins at its top. */
export const Upto = (props: {
  height: number | undefined
  of?: string
  testTag?: string
  padding?: [number, number, number, number]
  over?: number
  children: JSX.Element
}) => (
  <Show
    when={props.height}
    fallback={
      <Keeps over={props.over}>
        <Column width={props.over} padding={props.padding}>
          {props.children}
        </Column>
      </Keeps>
    }
  >
    {(height) => (
      <Show when={props.of ?? 'all'} keyed>
        {(_of) => (
          <Scroll
            testTag={props.testTag}
            height={height() + (props.padding?.[0] ?? 0) + (props.padding?.[2] ?? 0)}
            padding={props.padding}
          >
            {props.children}
          </Scroll>
        )}
      </Show>
    )}
  </Show>
)

/** The pictures `work` says, the ones there before when they are the same: a picture drawn again blinks. */
export const pictured = (work: () => Picture[]): Accessor<Picture[]> =>
  createMemo(work, undefined, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) })

/**
 * One view for each, kept for as long as its key is there: when something of
 * one changes only that view hears of it. `atOnce`: so many now, and as many
 * more at each turn, since a step of the script has to be a short one.
 */
export function Each<T>(props: {
  each: readonly T[]
  key: (one: T) => string
  atOnce?: number
  children: (one: Accessor<T>) => JSX.Element
}) {
  const byKey = createMemo(() => new Map(props.each.map((one) => [props.key(one), one])))
  const [shown, setShown] = createSignal(props.atOnce ?? Number.POSITIVE_INFINITY)
  createEffect(() => {
    if (shown() >= byKey().size) return
    const timer = setTimeout(() => setShown((n) => n + (props.atOnce ?? n)), 0)
    onCleanup(() => clearTimeout(timer))
  })
  return (
    <For each={[...byKey().keys()].slice(0, shown())}>
      {(key) => {
        const first = byKey().get(key) as T
        // One that goes is still read while its view is taken away.
        const one = createMemo((was: T) => byKey().get(key) ?? was, first)
        return props.children(one)
      }}
    </For>
  )
}

/** Before there is anything to show: reading, or why not. */
export function Waiting(props: { what: string; error: string; retry: () => void }) {
  const [late, setLate] = createSignal(false)
  createEffect(() => {
    if (props.error) return void setLate(false)
    const timer = setTimeout(() => setLate(true), LONG)
    onCleanup(() => clearTimeout(timer))
  })
  return (
    <Show
      when={props.error}
      fallback={
        <Column gap={12} padding={32} align="center">
          <Spinner testTag="loading" />
          <Show when={late()}>
            <Text testTag="late" role="small" tone="muted" align="center">
              The engine is slow to answer. Still reading.
            </Text>
          </Show>
        </Column>
      }
    >
      <EmptyState
        testTag="error"
        icon={iii.env.online ? 'circle-alert' : 'wifi-off'}
        title={`Couldn’t read ${props.what}`}
        description={props.error}
        actions={
          <Button testTag="retry" small enabled={iii.env.online} onPress={() => props.retry()}>
            Try again
          </Button>
        }
      />
    </Show>
  )
}

/** What was asked for and takes long, in words. */
export const Slow = () => (
  <Show when={waitingFor()}>
    <Row gap={10} padding={[8, 0]} testTag="slow">
      <Spinner size={16} />
      <Text role="small" tone="muted" weight={1}>
        {waitingFor()}
      </Text>
    </Row>
  </Show>
)

/** Over what a page shows: what takes long, that it couldn't be read again, and that nothing can be written (`disk`). */
export const Notices = (props: { stale: string; disk?: boolean; retry: () => void }) => {
  const said = () =>
    props.stale
      ? // The button beside it says that.
        `This may be out of date. ${props.stale.replace(/\. Try again$/, '')}`
      : props.disk
        ? 'The engine can’t write to its disk. You can look at everything, but notes can’t be kept until there is room on it.'
        : ''
  return (
    <Show when={said() || waitingFor()}>
      <Column padding={[4, 16]}>
        <Slow />
        <Show when={said()}>
          <Row gap={12} padding={[4, 0]}>
            <Text testTag={props.stale ? 'stale' : 'disk'} role="small" tone="warning" weight={1}>
              {said()}
            </Text>
            <Button testTag="refresh" small enabled={iii.env.online} onPress={() => props.retry()}>
              Try again
            </Button>
          </Row>
        </Show>
      </Column>
    </Show>
  )
}

/** A screen's picture, cut at its bottom; before it has one, its name on a plain card of its size. */
export function Shot(props: {
  picture: Picture
  radius: number
  label?: string
  testTag?: string
  onPress?: () => void
}) {
  return (
    <Show
      when={props.picture.file}
      fallback={
        <Card
          width={props.picture.w}
          height={props.picture.h}
          padding={8}
          a11yLabel={props.label ?? props.picture.title}
          testTag={props.testTag}
          onPress={props.onPress}
        >
          <Text role="small" tone="muted" maxLines={4}>
            {props.picture.title}
          </Text>
        </Card>
      }
    >
      {(file: Accessor<NonNullable<Picture['file']>>) => (
        <Image
          testTag={props.testTag}
          a11yLabel={props.label ?? props.picture.title}
          file={file()}
          width={props.picture.w}
          height={props.picture.h}
          fit="cover"
          anchor="top"
          region={props.picture.region}
          radius={props.radius}
          onPress={props.onPress}
        />
      )}
    </Show>
  )
}

/** The library, or a project of it, before the first canvas. */
export function NoCanvas() {
  return (
    <EmptyState
      testTag="empty"
      icon="layout-dashboard"
      title="No canvas yet"
      description="Ask an agent to draw the screens of what you have in mind. They come here, side by side, and you write on them what should change."
      actions={
        <Button testTag="ask" kind="primary" icon="message-circle" onPress={() => void ask()}>
          Ask an agent
        </Button>
      }
    />
  )
}

/** Said over screens that have no pictures: the canvas works, only they are missing. */
export const NoPicturesNotice = (props: { why: NoPictures | null }) => (
  <Show when={props.why}>{(said: Accessor<NoPictures>) => <NoPicturesNow why={said()} />}</Show>
)

function NoPicturesNow(props: { why: NoPictures }) {
  const missing = createMemo(() => props.why.code === 'chromium_missing')
  usePictures(missing)
  const coming = () => missing() && pictures()?.state === 'installing'
  const headline = () => {
    if (coming()) return 'Getting the browser that draws the pictures'
    return missing() ? 'The screens have no pictures yet' : 'Some pictures can’t be made now'
  }
  const detail = () => {
    if (coming()) {
      const far = pictures()?.progress
      return `${typeof far === 'number' ? `${Math.floor(far * 100)}% so far. ` : ''}It goes on when you leave.`
    }
    if (!missing()) return 'The browser that draws them doesn’t answer. They come by themselves once it does.'
    if (pictures()?.state === 'off')
      return 'The engine can’t install a browser by itself. Install Chrome on its computer.'
    if (pictures()?.why)
      return 'The browser couldn’t be installed. See that the engine has room and the internet, then try again.'
    return 'The engine needs a browser to draw them with, about 200 MB.'
  }
  return (
    <StatusPanel
      testTag="no-pictures"
      // Not before it is known whether one is on its way: nobody is offered what is coming.
      visible={!missing() || pictures() !== null}
      variant={coming() ? 'info' : 'warn'}
      icon="image"
      padding={[10, 16]}
      headline={headline()}
      detail={detail()}
      action={
        <Button
          testTag="install"
          small
          visible={missing() && !coming() && pictures()?.state !== 'off'}
          enabled={iii.env.online}
          onPress={() => void installPictures()}
        >
          {pictures()?.why ? 'Try again' : 'Install it'}
        </Button>
      }
    />
  )
}
