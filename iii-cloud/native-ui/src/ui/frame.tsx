/**
 * A project as it takes shape: every worker an "i" on the machine it runs on,
 * only its edge until it runs, stripes in place of its dot while it waits for
 * a value; then what is made for them. Solid is letters, as every other "i"
 * (ui/release.tsx), and the edge is a picture of the same size.
 */

import { Box, Card, Column, createMemo, Divider, For, iii, Row, Show, Text } from '@iii-dev/native-ui'
import { type Frame, type House, heard, houseLine, STEM, type Stem, stemEdge, stemOf } from '../model/begin'
import { stripes } from './bricks'
import { Boxes, Ink } from './ink'
import { room, Small } from './parts'

/** Five of them stand side by side on a phone. */
const cell = () => (room() === 'phone' ? 68 : 92)
/** What begins is one column, in the middle of a page with room for more. */
export const COLUMN = 720
export const column = () =>
  room() === 'phone' ? iii.env.width - 32 : Math.min(COLUMN, iii.env.width - (room() === 'desk' ? 314 : 64))

/** What it says, its picture says once for all of them. */
function Mark(props: { stem: Stem; up: boolean }) {
  const own = () => props.stem.own
  const at = () => stemOf(own())
  return (
    <Show
      when={props.up}
      fallback={
        <Show
          when={props.stem.waits.length}
          fallback={<Boxes color="grey" width={at().w} height={at().h} of={stemEdge(own())} />}
        >
          {/* A picture has one color: the dot is one, and the body another. */}
          <Column gap={at().gap}>
            <Boxes color="amber" width={at().w} height={at().dot} of={stripes(at().w, at().dot)} />
            <Boxes
              color="grey"
              width={at().w}
              height={at().body + STEM.under}
              of={[{ x: 0, y: 0, w: at().w, h: at().body, edge: 1.5 }]}
            />
          </Column>
        </Show>
      }
    >
      <Column>
        <Ink of={own() ? 'd' : 'd/b'} size={STEM.font} label={null} />
        {/* Two letters leave a line between them: a third one stands over it. */}
        <Show when={own()}>
          <Box contentAlign="center">
            <Ink of="b/b" size={STEM.font} label={null} />
            <Ink of="b" size={STEM.font} label={null} />
          </Box>
        </Show>
      </Column>
    </Show>
  )
}

function HouseView(props: { house: House; up: ReadonlySet<string>; wide: number }) {
  const stems = () => props.house.stems
  const across = () => Math.max(1, Math.min(stems().length, Math.floor(props.wide / cell())))
  /** Counted here and not by the screen: that one rounds each cell up, and then the last of five has no room. */
  const rows = createMemo(() =>
    Array.from({ length: Math.ceil(stems().length / across()) }, (_, i) =>
      stems().slice(i * across(), (i + 1) * across()),
    ),
  )
  return (
    <Column width={across() * cell()} gap={6}>
      <For each={rows()}>
        {(row) => (
          <Row align="end">
            <For each={row}>
              {(s) => (
                <Column width={cell()} align="center" gap={6} testTag={`stem:${s.name}`}>
                  <Mark stem={s} up={props.up.has(s.name)} />
                  <Text
                    role="codeSmall"
                    align="center"
                    maxLines={2}
                    tone={props.up.has(s.name) ? 'default' : 'secondary'}
                  >
                    {s.name}
                  </Text>
                </Column>
              )}
            </For>
          </Row>
        )}
      </For>
      <Show when={houseLine(props.house)}>
        {(line) => (
          <>
            <Divider />
            <Small maxLines={1}>{line()}</Small>
          </>
        )}
      </Show>
    </Column>
  )
}

export function FrameView(props: { of: Frame; up: ReadonlySet<string> }) {
  const wide = column
  return (
    <Column gap={16} width={wide()} testTag="frame">
      <Row gap={16} wrap align="end" testTag="picture" a11yLabel={heard(props.of, props.up)}>
        <For each={props.of.houses}>{(h) => <HouseView house={h} up={props.up} wide={wide()} />}</For>
      </Row>
      <Show when={props.of.stores.length}>
        <Row gap={8} wrap>
          <For each={props.of.stores}>
            {(s) => (
              <Card testTag={`store:${s.id}`} gap={0}>
                <Text role="smallStrong" maxLines={1}>
                  {`${s.kind} ${s.name}`}
                </Text>
                <Small maxLines={1}>
                  {props.up.has(s.id) ? 'It is there' : s.by ? `made for ${s.by}` : 'made for it'}
                </Small>
              </Card>
            )}
          </For>
        </Row>
      </Show>
    </Column>
  )
}
