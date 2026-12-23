/**
 * A project as it takes shape: every worker an "i" on the machine it runs on,
 * only its edge until it runs, stripes in place of its dot while it waits for
 * a value; then what is made for them. Solid is letters, as every other "i"
 * (ui/release.tsx), and the edge is a picture of the same size.
 */

import { Box, Card, Column, Divider, For, iii, Row, Show, Text } from '@iii-dev/native-ui'
import { bodyOf, type Frame, type House, heard, houseLine, STEM, type Stem, stemEdge, stemHeight } from '../model/begin'
import { stripes } from './bricks'
import { Boxes } from './ink'
import { room, Small } from './parts'

/** Five of them stand side by side on a phone. */
const cell = () => (room() === 'phone' ? 68 : 92)
/** What begins is one column, in the middle of a page with room for more. */
export const COLUMN = 720
export const column = () =>
  room() === 'phone' ? iii.env.width - 32 : Math.min(COLUMN, iii.env.width - (room() === 'desk' ? 314 : 64))

function Mark(props: { stem: Stem; up: boolean }) {
  const own = () => props.stem.own
  return (
    <Show
      when={props.up}
      fallback={
        <Show
          when={props.stem.waits.length}
          fallback={<Boxes color="grey" width={STEM.w} height={stemHeight(own())} of={stemEdge(own())} />}
        >
          {/* A picture has one color: the dot is one, and the body another. */}
          <Column gap={STEM.gap}>
            <Boxes color="amber" width={STEM.w} height={STEM.dot} of={stripes(STEM.w, STEM.dot)} />
            <Boxes
              color="grey"
              width={STEM.w}
              height={bodyOf(own())}
              of={[{ x: 0, y: 0, w: STEM.w, h: bodyOf(own()), edge: 1.5 }]}
            />
          </Column>
        </Show>
      }
    >
      <Column>
        <Text role="codeSmall" size={STEM.font}>
          {own() ? '▃' : '▃\n█'}
        </Text>
        {/* Two letters leave a line between them: a third one stands over it. */}
        <Show when={own()}>
          <Box contentAlign="center">
            <Text role="codeSmall" size={STEM.font}>
              {'█\n█'}
            </Text>
            <Text role="codeSmall" size={STEM.font}>
              █
            </Text>
          </Box>
        </Show>
      </Column>
    </Show>
  )
}

function HouseView(props: { house: House; up: ReadonlySet<string>; wide: number }) {
  const stems = () => props.house.stems
  const across = () => Math.max(1, Math.min(stems().length, Math.floor(props.wide / cell())))
  return (
    <Column width={across() * cell()} gap={6}>
      <Row wrap align="end">
        <For each={stems()}>
          {(s) => (
            <Column width={cell()} align="center" gap={6} testTag={`stem:${s.name}`}>
              <Mark stem={s} up={props.up.has(s.name)} />
              <Text role="codeSmall" align="center" maxLines={2} tone={props.up.has(s.name) ? 'default' : 'secondary'}>
                {s.name}
              </Text>
            </Column>
          )}
        </For>
      </Row>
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
