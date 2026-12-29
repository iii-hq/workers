/**
 * A text somebody wrote on GitHub (model/text): Markdown, its pictures and
 * videos through the worker, a fold for `<details>`. A link opens only when
 * the person presses it, and an address of the web asks first.
 */

import {
  type Accessor,
  Button,
  Column,
  createMemo,
  createSignal,
  Index,
  iii,
  ListRow,
  Markdown,
  type MarkdownImages,
  Match,
  Segmented,
  Show,
  Text,
  Video,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { openGoal } from './actions'
import type { Ref } from './model/api'
import { beginning, LONG, WHOLE } from './model/much'
import { type Block, blocks, fileOf, imagesIn, type Shot, type Sizes, sizesIn, target } from './model/text'
import { Staged, smaller } from './shots'
import { isWide } from './ui'

/** Where the text is, for the page of one of its pictures. */
export interface Place extends Ref {
  artifact?: number
  version?: number
}

export const openPicture = (at: Place, url: string): void => {
  const params: Record<string, string | number> = { repo: at.repo, number: at.number, url }
  if (at.artifact !== undefined) params.artifact = at.artifact
  if (at.version !== undefined) params.version = at.version
  void iii.nav.push('picture', params)
}

export function follow(href: string, from: string): void {
  const to = target(href, from)
  if (!to) return
  if ('url' in to) void iii.openUrl(to.url)
  else openGoal(to)
}

/**
 * How it begins, and more of it when asked for. `on`: where all of it is on
 * GitHub, for one that has more than is drawn here, or (`cut`) than was sent.
 */
export function Body(props: {
  text: string
  at: Place
  on: string | null
  cut?: boolean
  dense?: boolean
  empty?: string
  most?: number
}) {
  const most = () => props.most ?? 2 * LONG
  const [room, setRoom] = createSignal(1)
  const shown = createMemo(() => beginning(props.text, Math.min(WHOLE, room() * most())))
  const more = () => shown().length < props.text.length
  const all = createMemo(() => blocks(shown()))
  const sizes = createMemo(() => sizesIn(shown()))
  return (
    <Show
      when={all().length}
      fallback={
        <Text tone="muted" visible={!!props.empty}>
          {props.empty ?? ''}
        </Text>
      }
    >
      <Column gap={8}>
        <Blocks blocks={all()} sizes={sizes()} at={props.at} dense={props.dense} />
        <Show
          when={more() && room() * most() < WHOLE}
          fallback={
            <Show when={(more() || !!props.cut) && props.on}>
              {(on: Accessor<string>) => (
                <Button
                  testTag="rest-of-text"
                  kind="ghost"
                  small
                  icon="external-link"
                  alignSelf="start"
                  onPress={() => void iii.openUrl(on())}
                >
                  The rest is on GitHub
                </Button>
              )}
            </Show>
          }
        >
          <Button testTag="more-text" kind="ghost" small alignSelf="start" onPress={() => setRoom(room() + 1)}>
            Show more
          </Button>
        </Show>
      </Column>
    </Show>
  )
}

function Blocks(props: { blocks: Block[]; sizes: Sizes; at: Place; dense?: boolean }) {
  return (
    <Column gap={props.dense ? 8 : 12}>
      <Index each={props.blocks}>
        {(block) => (
          <Choose>
            <Match when={as(block(), 'text')}>
              {(b) => <Words text={b().text} sizes={props.sizes} at={props.at} dense={props.dense} />}
            </Match>
            <Match when={as(block(), 'picture')}>
              {(b) => <Picture shot={b().shot} sizes={props.sizes} at={props.at} dense={props.dense} />}
            </Match>
            <Match when={as(block(), 'compare')}>
              {(b) => (
                <Compare sizes={props.sizes} before={b().before} after={b().after} names={b().names} at={props.at} />
              )}
            </Match>
            <Match when={as(block(), 'video')}>{(b) => <Film url={b().url} at={props.at} />}</Match>
            <Match when={as(block(), 'fold')}>
              {(b) => (
                <Fold title={b().title} blocks={b().blocks} sizes={props.sizes} at={props.at} dense={props.dense} />
              )}
            </Match>
          </Choose>
        )}
      </Index>
    </Column>
  )
}
const as = <K extends Block['kind']>(b: Block, kind: K) => (b.kind === kind ? (b as Extract<Block, { kind: K }>) : null)

function Words(props: { text: string; sizes: Sizes; at: Place; dense?: boolean }) {
  const images = (): MarkdownImages | undefined => {
    const urls = imagesIn(props.text)
    if (!urls.length) return undefined
    return Object.fromEntries(
      urls.map((u) => {
        const size = props.sizes[u]
        const room = isWide() ? 720 : (iii.env.width || 390) - 32
        return [u, { file: smaller(props.at, u, Math.min(size?.w ?? room, room)), ...size }]
      }),
    )
  }
  return (
    <Markdown
      text={props.text}
      dense={props.dense}
      selectable
      images={images()}
      onLink={(href) => follow(href, props.at.repo)}
      onOpen={(url) => openPicture(props.at, url)}
    />
  )
}

/** A picture on its own, on its stage, with what its author says it shows. */
function Picture(props: { shot: Shot; sizes: Sizes; at: Place; dense?: boolean; caption?: string }) {
  return (
    <Column gap={6}>
      <Staged
        at={props.at}
        url={props.shot.url}
        alt={props.shot.alt}
        size={props.sizes[props.shot.url]}
        small={props.dense}
        onPress={() => openPicture(props.at, props.shot.url)}
      />
      <Text role="small" tone="muted" visible={!!(props.caption ?? props.shot.alt)}>
        {props.caption ?? props.shot.alt}
      </Text>
    </Column>
  )
}

/** How it was and how it is, one at a time in the same place. */
function Compare(props: { sizes: Sizes; before: Shot; after: Shot; names: [string, string]; at: Place }) {
  const [side, setSide] = createSignal(1)
  const shot = () => (side() ? props.after : props.before)
  return (
    <Column gap={10}>
      <Segmented options={props.names} selected={side()} onSelect={setSide} />
      <Picture
        shot={shot()}
        sizes={props.sizes}
        at={props.at}
        caption={side() || !shot().alt ? shot().alt : `${props.names[0]}: ${lower(shot().alt)}`}
      />
    </Column>
  )
}
const lower = (s: string) => (/^[A-Z][a-z]/.test(s) ? s[0].toLowerCase() + s.slice(1) : s)

export function Film(props: { url: string; at: Place; label?: string }) {
  const [failed, setFailed] = createSignal('')
  return (
    <Column gap={6}>
      <Video src={fileOf(props.at, props.url)} label={props.label ?? 'A recording'} width={-1} onError={setFailed} />
      <Show when={failed()}>
        {(why: Accessor<string>) => (
          <Text role="small" tone="muted" onPress={() => void iii.openUrl(props.url)}>
            {`It can’t play here: ${why()} Open it on GitHub.`}
          </Text>
        )}
      </Show>
    </Column>
  )
}

function Fold(props: { title: string; blocks: Block[]; sizes: Sizes; at: Place; dense?: boolean }) {
  const [shown, setShown] = createSignal(false)
  return (
    <Column gap={8}>
      <ListRow title={props.title} expandable expanded={shown()} onPress={() => setShown(!shown())} />
      <Show when={shown()}>
        <Column padding={[0, 0, 0, 12]}>
          <Blocks blocks={props.blocks} sizes={props.sizes} at={props.at} dense={props.dense} />
        </Column>
      </Show>
    </Column>
  )
}
