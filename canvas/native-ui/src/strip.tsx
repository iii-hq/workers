/** The rounds along the bottom of a wide window, the oldest first: a tap shows the canvas as it was after one. */

import { type Block, Blocks, Card, Column, createMemo, Divider, For, Row, Scroll, Show, Text } from '@iii-dev/native-ui'
import type { Desk } from './desk'
import type { Round } from './model/api'
import { blocksLabel, count, isBlank, openBlocks, roundLine } from './model/words'

/** Cells side by side before they scroll. */
const SIDE_BY_SIDE = 4
const CELL = 210
const MOST_BLOCKS = 12

export function RoundStrip(props: { desk: Desk }) {
  const { desk } = props
  const rounds = createMemo(() => (desk.drawing()?.rounds ?? []).filter((r) => !isBlank(r)).reverse())
  const newest = () => rounds()[rounds().length - 1]?.round
  /** The notes being written are a round to be, once there is one. */
  const coming = () => desk.drafts().length > 0
  const many = () => rounds().length + (coming() ? 1 : 0)
  const isNow = (r: Round) => desk.past() === null && !coming() && r.round === newest()
  const cells = () => (
    <>
      <For each={rounds()}>
        {(r) => (
          <Cell
            tag={`round-${r.round}`}
            wide={many() <= SIDE_BY_SIDE}
            title={r.title}
            line={roundLine(r)}
            blocks={blocksOf(r, desk, isNow(r))}
            label={blocksLabel(r)}
            selected={desk.past() === r.round || isNow(r)}
            onPress={() => desk.seePast(r.round === newest() || r.status !== 'done' ? null : r.round)}
            onLongPress={() => desk.openRound(r.round)}
          />
        )}
      </For>
      <Show when={coming()}>
        <Cell
          tag="round-next"
          wide={many() <= SIDE_BY_SIDE}
          title={`Round ${desk.next()}`}
          line={`${count(desk.drafts().length, 'note')}, not sent`}
          blocks={desk.drafts().map(() => ({ state: 'todo' }))}
          label={`${count(desk.drafts().length, 'note')}, not sent`}
          selected={desk.past() === null}
          onPress={() => desk.seePast(null)}
        />
      </Show>
    </>
  )
  return (
    <Show when={many()}>
      <Column testTag="strip">
        <Divider />
        <Show
          when={many() > SIDE_BY_SIDE}
          fallback={
            <Row gap={6} padding={[6, 8]} align="start">
              {cells()}
              <Column weight={SIDE_BY_SIDE - many()} visible={many() < SIDE_BY_SIDE} />
            </Row>
          }
        >
          <Scroll axis="horizontal" gap={6} padding={[6, 8]} snap="start" at={many() - 1}>
            {cells()}
          </Scroll>
        </Show>
      </Column>
    </Show>
  )
}

function Cell(props: {
  tag: string
  wide: boolean
  title: string
  line: string
  blocks: Block[]
  label: string
  selected: boolean
  onPress: () => void
  onLongPress?: () => void
}) {
  return (
    <Card
      testTag={props.tag}
      weight={props.wide ? 1 : 0}
      width={props.wide ? undefined : CELL}
      padding={[9, 12]}
      gap={6}
      selected={props.selected}
      onPress={props.onPress}
      onLongPress={props.onLongPress}
    >
      <Blocks label={props.label} height={10} width={-1} items={props.blocks} />
      <Column gap={1}>
        <Text role="smallStrong" maxLines={1}>
          {props.title}
        </Text>
        <Text role="small" tone="muted" maxLines={1}>
          {props.line}
        </Text>
      </Column>
    </Card>
  )
}

/** One block for each screen it drew; for each note while they are being answered, and for the round just done. */
export function blocksOf(r: Round, desk: Desk, now: boolean): Block[] {
  if (r.status === 'sent' || r.status === 'drawing') return openBlocks(r, desk.boards())
  const n = now && r.notes ? r.notes : r.changes
  return Array.from({ length: Math.max(1, Math.min(MOST_BLOCKS, n)) }, () => ({ state: now ? 'done' : 'past' }))
}
