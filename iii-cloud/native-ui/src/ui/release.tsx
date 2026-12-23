/**
 * A version as the "i" of iii: the dot over its stem, solid where it runs, a
 * dot over an empty stem on its way, only the empty stem where it is missing.
 * The catalogue has no such drawing yet (`Release` comes with catalogue 8):
 * this file draws it from today's pieces, and is the only one to change when
 * it does.
 */

import { Column, type Hue, Meter, Row, Show, StatusDot, Text, type Tone } from '@iii-dev/native-ui'

export type ReleaseState = 'live' | 'past' | 'coming' | 'missing' | 'failed'

const WORD: Record<ReleaseState, string> = {
  live: 'serves',
  past: 'served before',
  coming: 'on its way',
  missing: 'not here yet',
  failed: 'didn’t go live',
}

export function Release(props: {
  state: ReleaseState
  hue?: Hue
  /** How tall it is, dp. */
  size?: number
  /** What a screen reader says; missing = the state's word. */
  label?: string
  testTag?: string
}) {
  const size = () => props.size ?? 20
  const dot = () => Math.max(4, Math.round(size() * 0.28))
  const stem = () => Math.max(6, size() - dot() - 2)
  const filled = () => props.state === 'live' || props.state === 'failed' || props.state === 'past'
  const tone = (): Tone => (props.state === 'failed' ? 'danger' : props.state === 'past' ? 'faint' : 'default')
  return (
    <Column
      gap={2}
      align="center"
      width={dot() + 4}
      testTag={props.testTag}
      a11yLabel={props.label ?? WORD[props.state]}
    >
      <Show when={props.state !== 'missing'} fallback={<Column height={dot()} />}>
        <StatusDot
          size={dot()}
          tone={props.state === 'failed' ? 'alert' : 'ink'}
          hue={props.state === 'live' || props.state === 'coming' ? (props.hue ?? 'none') : 'none'}
          pulse={props.state === 'coming'}
        />
      </Show>
      <Meter
        width={dot()}
        height={stem()}
        thickness={stem()}
        values={[filled() ? 1 : 0]}
        max={1}
        hues={[props.hue ?? 'blue']}
        tones={[tone()]}
      />
    </Column>
  )
}

/**
 * One commit of an environment's "i", drawn down a column: the dot and the
 * top of the stem at the commit that serves, the stem at every older one, an
 * empty stem where it is on its way, nothing where it is missing.
 */
export function Block(props: { part: 'top' | 'stem' | ReleaseState; hue?: Hue; label: string; testTag?: string }) {
  return (
    <Show
      when={props.part === 'stem'}
      fallback={
        <Show
          when={props.part !== 'missing'}
          fallback={
            <Column
              width={12}
              height={30}
              align="center"
              justify="center"
              a11yLabel={props.label}
              testTag={props.testTag}
            >
              <StatusDot size={3} tone="ink" />
            </Column>
          }
        >
          <Release
            testTag={props.testTag}
            state={props.part === 'top' ? 'live' : (props.part as ReleaseState)}
            hue={props.hue}
            size={30}
            label={props.label}
          />
        </Show>
      }
    >
      <Meter
        testTag={props.testTag}
        a11yLabel={props.label}
        width={8}
        height={30}
        thickness={30}
        values={[1]}
        max={1}
        hues={[props.hue ?? 'blue']}
      />
    </Show>
  )
}

/** The "i" with its number beside it. */
export function ReleaseTag(props: { number: number; state: ReleaseState; hue?: Hue; size?: number; testTag?: string }) {
  return (
    <Row gap={4} align="center" testTag={props.testTag}>
      <Release state={props.state} hue={props.hue} size={props.size ?? 16} />
      <Text role="codeSmall" tone={props.state === 'live' ? 'default' : 'muted'} maxLines={1}>
        {`#${props.number}`}
      </Text>
    </Row>
  )
}

/** Six stages, one after the other: how far a version has come. */
export function Stages(props: { done: number; of: number; hue?: Hue; label: string; testTag?: string }) {
  return (
    <Row gap={3} testTag={props.testTag} a11yLabel={props.label}>
      {Array.from({ length: props.of }, (_, i) => (
        <Meter
          weight={1}
          thickness={4}
          max={1}
          values={[props.done > i ? 1 : props.done === i ? 0.5 : 0]}
          hues={[props.hue ?? 'blue']}
        />
      ))}
      <Show when={props.of === 0}>
        <Text role="small" text="" />
      </Show>
    </Row>
  )
}
