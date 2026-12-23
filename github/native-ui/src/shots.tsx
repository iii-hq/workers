/**
 * Pictures of what was built, always whole in shape and on a quiet surface: a
 * white screen on a white page has no edge of its own. How wide and tall one
 * is comes from the text it is in, else from the file.
 */
import { Card, Column, createMemo, Icon, Image, iii, Show, Text } from '@iii-dev/native-ui'
import type { Ref } from './model/api'
import { fileOf } from './model/text'
import { type Shape, shapeOf } from './store'
import { isWide } from './ui'

const useShape = (of: { at: Ref; url: string; size?: Shape }) => {
  const read = createMemo(() => (of.size ? null : shapeOf(of.at, of.url)))
  return () => of.size ?? read()?.() ?? null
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
  return (
    <Card
      testTag={props.testTag}
      padding={props.selected === undefined ? 1 : 3}
      selected={props.selected}
      tone={props.selected ? 'accent' : 'default'}
      a11yLabel={props.alt || 'Picture'}
      onPress={props.onPress}
    >
      <Image
        file={fileOf(props.at.repo, props.at.number, props.url)}
        a11yLabel={props.alt || 'Picture'}
        width={width()}
        height={props.height}
        fit="cover"
        anchor="top"
        radius={props.height > 100 ? 11 : 9}
      />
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
    <Show when={props.url} keyed>
      {(url: string) => (
        <Image
          file={fileOf(props.at.repo, props.at.number, url)}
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
