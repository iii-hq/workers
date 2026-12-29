/** The pictures of a text or of an artifact, one on the whole screen: swipe to the next, or bring one closer. */

import {
  type Accessor,
  Box,
  Column,
  createMemo,
  createSignal,
  EmptyState,
  For,
  IconButton,
  iii,
  type JsonObject,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { Film } from '../body'
import { num, type Ref, text } from '../model/api'
import { around, type Frame, framesOf } from '../model/text'
import { Sharp } from '../shots'
import { artifactSlot, itemSlot, useAhead, useSlot } from '../store'
import { Waiting } from '../ui'
import { refOf } from './item'

/** Every picture and video of the text it was opened from; one that is in none of them stands alone. */
function useFrames(at: Ref, url: string, artifact: number | null, version: number | null) {
  const made = useSlot(() => (artifact !== null ? artifactSlot(at, artifact, version) : null))
  const item = useSlot(() => (artifact === null ? itemSlot(at) : null))
  const all = createMemo<Frame[]>(() => {
    const body = artifact !== null ? made.value()?.body : item.value()?.body
    if (body === undefined) return []
    const found = framesOf(body)
    const has = (f: Frame) => f.url === url || f.before?.url === url
    if (found.some(has)) return found
    // In a comment: all of that comment's.
    const said = (item.value()?.talk ?? []).flatMap((e) => [
      e.body,
      ...e.threads.flatMap((t) => t.comments.map((c) => c.body)),
    ])
    // Many can name it: the first few that do are looked at.
    for (const b of said.filter((b) => b.includes(url)).slice(0, 3)) {
      const there = framesOf(b)
      if (there.some(has)) return there
    }
    return [{ url, alt: '', video: false, before: null }]
  })
  return { all, of: artifact !== null ? made : item, name: () => made.value()?.name }
}

export function PicturePage(props: { params: JsonObject }) {
  const at = refOf(props.params)
  const url = text(props.params.url)
  const artifact = num(props.params.artifact) || null
  const { all, of, name } = useFrames(at, url, artifact, num(props.params.version) || null)
  const first = createMemo(() =>
    Math.max(
      0,
      all().findIndex((f) => f.url === url || f.before?.url === url),
    ),
  )
  const [picked, setPicked] = createSignal<number | null>(null)
  const index = () => Math.min(picked() ?? first(), Math.max(0, all().length - 1))
  useAhead(
    () => at,
    () => around(all(), index()),
  )
  const [near, setNear] = createSignal(false)
  const [side, setSide] = createSignal(1)
  const frame = (): Frame | undefined => all()[index()]
  const go = (n: number) => {
    if (n < 0 || n >= all().length) return
    setNear(false)
    setSide(1)
    setPicked(n)
  }
  const urlOf = (f: Frame) => (side() || !f.before ? f.url : f.before.url)
  const said = () => {
    const f = frame()
    if (!f) return ''
    const now = side() || !f.before ? f.alt : f.before.alt
    return side() || !now ? now : `Before: ${now}`
  }
  // A touch narrower than the page, so that the next one is felt.
  const width = () => Math.max(240, (iii.env.width || 360) - 32)
  return (
    <Page
      title={all().length > 1 ? `${index() + 1} of ${all().length}` : 'Picture'}
      subtitle={name() ?? `${at.repo}#${at.number}`}
      actions={
        <IconButton
          testTag="closer"
          icon={near() ? 'zoom-out' : 'zoom-in'}
          label={near() ? 'See all of it' : 'See it closer'}
          visible={!!frame() && !frame()?.video}
          onPress={() => setNear(!near())}
        />
      }
      bottom={
        <Show when={frame()}>
          {(f: Accessor<Frame>) => (
            <Column gap={10} padding={[12, 16]} align="center">
              <Text testTag="caption" align="center" maxLines={4} visible={!!said()}>
                {said()}
              </Text>
              <Show when={f().before}>
                <Segmented testTag="side" options={['Before', 'After']} selected={side()} onSelect={setSide} />
              </Show>
              <Text role="small" tone="muted" visible={!f().before && all().some((x) => x.before)}>
                New here: there is nothing before
              </Text>
            </Column>
          )}
        </Show>
      }
      shortcuts={[
        { id: 'next', keys: 'right', label: 'The next one' },
        { id: 'back', keys: 'left', label: 'The one before' },
      ]}
      onShortcut={(id) => go(index() + (id === 'next' ? 1 : -1))}
    >
      <Show when={all().length} fallback={<Waiting of={of} />}>
        <Show
          when={!near()}
          fallback={
            <Sharp
              testTag="near"
              at={at}
              url={urlOf(frame() as Frame)}
              alt={said()}
              weight={1}
              width={-1}
              zoom
              fit="contain"
            />
          }
        >
          {/* Made again when a foldable opens or closes: a track whose slides change their width stays where it was. */}
          <Show when={width()} keyed>
            {(wide: number) => (
              <Row weight={1} align="center">
                <Scroll
                  testTag="track"
                  weight={1}
                  height={-1}
                  axis="horizontal"
                  gap={16}
                  padding={[8, 16]}
                  snap="center"
                  at={index()}
                  onSelect={(n: number) => go(n)}
                >
                  <For each={all()}>
                    {(f, i) => (
                      <Slide
                        at={at}
                        frame={f}
                        url={i() === index() ? urlOf(f) : f.url}
                        width={wide}
                        near={Math.abs(i() - index()) <= 1}
                        later={i() !== index()}
                      />
                    )}
                  </For>
                </Scroll>
              </Row>
            )}
          </Show>
        </Show>
      </Show>
    </Page>
  )
}

/** One picture; it is only fetched when it is on screen or next to it. */
function Slide(props: { at: Ref; frame: Frame; url: string; width: number; near: boolean; later: boolean }) {
  const [failed, setFailed] = createSignal('')
  return (
    <Box width={props.width} height={-1} contentAlign="center">
      <Show when={props.near}>
        <Show when={!props.frame.video} fallback={<Film url={props.frame.url} at={props.at} label={props.frame.alt} />}>
          <Show
            when={!failed()}
            fallback={<EmptyState icon="image" title="This picture can’t be shown" description={failed()} />}
          >
            <Sharp
              at={props.at}
              url={props.url}
              alt={props.frame.alt}
              later={props.later}
              width={-1}
              height={-1}
              fit="contain"
              onError={setFailed}
            />
          </Show>
        </Show>
      </Show>
    </Box>
  )
}
