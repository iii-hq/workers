/** The pieces the pages share. */
import { Band, Button, EmptyState, For, type IconName, iii, type JSX, Row, Show, Text } from '@iii-dev/native-ui'
import type { Problem, Remedy } from './problem'

/** Wide is a page of 600 or more; a host that doesn't say is taken for a plain phone or a plain computer. */
const room = (): number => iii.env.width || (iii.env.windowClass === 'wide' ? 1280 : 390)
export const isWide = (): boolean => room() >= 600
/** One column and one row of the covers, in dp. A row is an eighth of what is under the page's header, 56 on a computer. */
export const unit = () => room() / (isWide() ? 12 : 6)
const row = () => (isWide() ? Math.max(88, ((iii.env.height || 900) - HEADER) / 8) : unit() * 0.98)
const HEADER = 56
export const gap = () => (isWide() ? 4 : 3)
/** How tall `n` rows are, without the gap under them. */
export const tall = (n: number) => Math.round(row() * n - gap())

/** Words on a picture, in its bottom corner: near-black in both themes, as wide as they are. */
export const Label = (props: { children: JSX.Element }) => (
  <Band ground="black" alignSelf="start" padding={[9, 14, 10, 14]} gap={2}>
    {props.children}
  </Band>
)

const DO: Record<Remedy, { label: string; icon: IconName }> = {
  again: { label: 'Try again', icon: 'refresh-cw' },
  edit: { label: 'Edit bucket', icon: 'pencil' },
  buckets: { label: 'Back to buckets', icon: 'arrow-left' },
}

export const Trouble = (props: { of: Problem; onDo(what: Remedy): void }) => (
  <EmptyState
    testTag="problem"
    icon="triangle-alert"
    title={props.of.title}
    description={props.of.words}
    actions={
      <Row gap={8}>
        <For each={props.of.remedies}>
          {(r) => (
            <Button testTag={`do-${r}`} small icon={DO[r].icon} onPress={() => props.onDo(r)}>
              {DO[r].label}
            </Button>
          )}
        </For>
      </Row>
    }
  />
)

/** A line that asks nothing and may go away. */
export const Notice = (props: { tag: string; text: string; act?: { label: string; run(): void } }) => (
  <Row gap={10} align="center" padding={[8, 16, 8, 16]}>
    <Text testTag={props.tag} role="small" tone="secondary" weight={1}>
      {props.text}
    </Text>
    <Show when={props.act}>
      {(act) => (
        <Button testTag={`${props.tag}-do`} small onPress={() => act().run()}>
          {act().label}
        </Button>
      )}
    </Show>
  </Row>
)
