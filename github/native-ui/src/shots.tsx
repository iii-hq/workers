/**
 * Pictures of what was built, always whole in shape and on a quiet surface: a
 * white screen on a white page has no edge of its own. How wide and tall one
 * is comes from the text it is in, else from the file.
 */
import {
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  type HostFile,
  Icon,
  Image,
  type ImageProps,
  iii,
  onCleanup,
  Show,
  splitProps,
  Text,
} from '@iii-dev/native-ui'
import type { Ref } from './model/api'
import { fileOf, SMALL } from './model/text'
import { reader, type Shape, shapeOf } from './store'
import { isWide, under } from './ui'

const useShape = (of: { at: Ref; url: string; size?: Shape }) => {
  const read = createMemo(() => (of.size ? null : shapeOf(of.at, of.url)))
  return () => of.size ?? read()?.()
}

/** By address, how wide the widest smaller one is that was drawn: this device has it at once. */
const smalls = new Map<string, number>()
/** By address, since when the whole one is drawn. */
const wholes = new Map<string, number>()
/** On screen this long it is taken to be there: the app says nothing when a file is. */
const THERE = 3000
const note = (all: Map<string, number>, url: string, n: number) => {
  if (all.size > 500) all.clear()
  all.set(url, n)
}

/** A picture for a place `room` points wide; the whole one where that is no wider. */
export function smaller(at: Ref, url: string, room: number, shape?: Shape | null): HostFile {
  // iii.env doesn't say how many pixels a point has here: as many as most phones, or most other screens.
  const px = room * (/^(android|ios)$/.test(iii.env.platform) ? 3 : 2)
  const width = Math.max(SMALL.find((w) => w >= px) ?? 9999, smalls.get(url) ?? 0)
  if (width > SMALL[3] || (shape && shape.w <= width)) {
    note(wholes, url, 0)
    return fileOf(at, url, reader())
  }
  note(smalls, url, width)
  return fileOf(at, url, reader(), width)
}

/**
 * A picture to look at, whole: what is written in it is sharp. The smaller one
 * comes first, which was on screen a moment ago or takes a moment. The app
 * lets go of a file for the next one, so it has that long. One that can't be
 * had leaves the whole one to say why. `later`: another one is looked at.
 */
export function Sharp(props: Omit<ImageProps, 'file'> & { at: Ref; url: string; alt: string; later?: boolean }) {
  const [own, rest] = splitProps(props, ['at', 'url', 'alt', 'later', 'onError'])
  return (
    <Show when={own.url} keyed>
      {(url: string) => {
        const small = smalls.get(url)
        const [whole, setWhole] = createSignal(Date.now() - (wholes.get(url) ?? Date.now()) > THERE)
        createEffect(() => {
          if (whole()) {
            if (wholes.has(url)) return
            const since = Date.now()
            note(wholes, url, since)
            // Off the screen before that: the next time begins with the smaller one again.
            return onCleanup(() => void (Date.now() - since > THERE || wholes.delete(url)))
          }
          const timer = setTimeout(() => setWhole(true), own.later ? 1500 : small ? 150 : 400)
          onCleanup(() => clearTimeout(timer))
        })
        return (
          <Image
            {...rest}
            file={fileOf(own.at, url, reader(), whole() ? 0 : (small ?? SMALL[0]))}
            a11yLabel={own.alt || 'Picture'}
            onError={(why) => (whole() ? own.onError?.(why) : setWhole(true))}
          />
        )
      }}
    </Show>
  )
}

/** In a strip: as tall as the others and as wide as its shape asks, from its top. */
export function Tile(props: {
  at: Ref
  url: string
  alt: string
  height: number
  size?: Shape
  selected?: boolean
  testTag?: string
  onPress?: () => void
}) {
  const shape = useShape(props)
  const width = () => {
    const s = shape()
    const own = s ? Math.round((props.height * s.w) / s.h) : 0
    return own ? Math.min(Math.max(own, props.height * 0.4), props.height * 1.6) : props.height / 2
  }
  // As tall as the tile, a wide one goes past its sides.
  const drawn = () => {
    const s = shape()
    return s ? Math.max(width(), (props.height * s.w) / s.h) : width()
  }
  return (
    <Card
      testTag={props.testTag}
      padding={props.selected === undefined ? 1 : 3}
      selected={props.selected}
      tone={props.selected ? 'accent' : 'default'}
      a11yLabel={props.alt || 'Picture'}
      onPress={props.onPress}
    >
      <Show when={shape() !== undefined} fallback={<Column width={width()} height={props.height} />}>
        <Image
          file={smaller(props.at, props.url, drawn(), shape())}
          a11yLabel={props.alt || 'Picture'}
          width={width()}
          height={props.height}
          fit="cover"
          anchor="top"
          radius={props.height > 100 ? 11 : 9}
        />
      </Show>
    </Card>
  )
}

/** The same for a recording, which has no picture before it plays. */
export function FilmTile(props: { height: number; selected?: boolean; testTag?: string; onPress?: () => void }) {
  return (
    <Card
      testTag={props.testTag}
      padding={props.selected === undefined ? 1 : 3}
      selected={props.selected}
      tone={props.selected ? 'accent' : 'default'}
      a11yLabel="The recording"
      onPress={props.onPress}
    >
      <Column
        width={props.height > 100 ? props.height / 2 : 52}
        height={props.height}
        align="center"
        justify="center"
        gap={6}
      >
        <Icon name="play" size={props.height > 100 ? 22 : 16} />
        <Text role="small" tone="muted" visible={props.height > 100}>
          Video
        </Text>
      </Column>
    </Card>
  )
}

/**
 * On a page of its own, whole, in all the room that its parent's layout leaves.
 * A small one is drawn at twice its size and no more. `beside`: how many share the width.
 */
export function Filling(props: { at: Ref; url: string; alt: string; beside?: number }) {
  const shape = useShape(props)
  const small = createMemo(() => {
    const s = shape()
    if (!s) return null
    // How much room there is the layout knows; this is less than that, whatever is beside it and under it.
    const w = ((iii.env.width || 1280) - (under(1100) ? 40 : 720)) / (props.beside ?? 1)
    const h = (iii.env.height || 800) - 300
    return 2 * s.w <= w && 2 * s.h <= h ? { w: 2 * s.w, h: 2 * s.h } : null
  })
  return (
    <Column weight={1} width={-1} align="center" justify="center">
      <Sharp
        testTag="picture"
        at={props.at}
        url={props.url}
        alt={props.alt}
        weight={small() ? 0 : 1}
        width={small()?.w ?? -1}
        height={small()?.h}
        fit="contain"
        zoom
      />
    </Column>
  )
}

/** On its own, whole: never larger than it is, nor than `room` by `most`. */
export function Whole(props: {
  at: Ref
  url: string
  alt: string
  room: number
  most: number
  size?: Shape
  zoom?: boolean
  onPress?: () => void
}) {
  const shape = useShape(props)
  const box = () => {
    const s = shape()
    if (!s) return { w: props.room, h: Math.min(props.most, 360) }
    const k = Math.min(1, props.room / s.w, props.most / s.h)
    return { w: Math.max(24, Math.round(s.w * k)), h: Math.max(24, Math.round(s.h * k)) }
  }
  return (
    <Show when={shape() !== undefined && props.url} keyed fallback={<Column width={box().w} height={box().h} />}>
      {(url: string) => (
        <Image
          file={smaller(props.at, url, box().w, shape())}
          a11yLabel={props.alt || 'Picture'}
          width={box().w}
          height={box().h}
          fit="contain"
          radius={10}
          zoom={props.zoom}
          onPress={props.onPress}
        />
      )}
    </Show>
  )
}

/** In a text: on its stage, in the middle of the page. */
export function Staged(props: {
  at: Ref
  url: string
  alt: string
  size?: Shape
  small?: boolean
  onPress: () => void
}) {
  const room = () => (isWide() ? 520 : Math.min(600, (iii.env.width || 390) - 66))
  // With its caption under it, over the page's foot, below a title and a few lines of text.
  const most = () => {
    const page = iii.env.height || 844
    return isWide() ? Math.min(560, Math.max(320, page - 340)) : Math.min(500, Math.max(300, page - 464))
  }
  return (
    <Card padding={16} onPress={props.onPress}>
      <Column width={-1} align="center">
        <Whole
          at={props.at}
          url={props.url}
          alt={props.alt}
          size={props.size}
          room={props.small ? Math.min(280, room()) : room()}
          most={props.small ? 260 : most()}
          onPress={props.onPress}
        />
      </Column>
    </Card>
  )
}
