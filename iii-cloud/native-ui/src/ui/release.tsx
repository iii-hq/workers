/**
 * A version as the "i" of iii: a square dot over a square body, in the ink
 * and never in the color of a project. Solid where it serves, grey once
 * another took its place, only its edge while it is on its way, a red body
 * without its dot where it never went live.
 *
 * `Release` comes with catalogue 8: this file draws it from today's pieces,
 * and is the only one to change when it does. A solid one is in the ink, and
 * grows with the person's text; the edge of one on its way is a picture
 * (ui/ink.tsx).
 */

import { Meter, Row, Show, Text, type Tone } from '@iii-dev/native-ui'
import { BOX, edgeOf, type Size } from '../model/release'
import { Boxes, Ink } from './ink'

export type ReleaseState = 'live' | 'past' | 'coming' | 'missing' | 'failed'

export const WORD: Record<ReleaseState, string> = {
  live: 'serves',
  past: 'served before',
  coming: 'on its way',
  missing: 'not here yet',
  failed: 'didn’t go live',
}
const TONE: Record<Exclude<ReleaseState, 'coming'>, Tone> = {
  live: 'default',
  past: 'faint',
  missing: 'faint',
  failed: 'danger',
}
/** Without its dot where it never served. */
export const DRAWN: Record<Exclude<ReleaseState, 'coming'>, string> = {
  live: 'd/b',
  past: 'd/b',
  failed: ' /b',
  missing: '-',
}

export function Release(props: {
  state: ReleaseState
  size?: Size
  /** How much of its body is there, while it is on its way. */
  done?: number
  /** What a screen reader says; missing = the state's word, null = what is around it says so. */
  label?: string | null
  testTag?: string
}) {
  const size = () => props.size ?? 'small'
  const label = () => (props.label === undefined ? WORD[props.state] : props.label)
  return (
    <Show
      when={props.state !== 'coming' && props.state}
      fallback={
        <Boxes
          testTag={props.testTag}
          label={label() ?? undefined}
          color="grey"
          width={BOX[size()].w}
          height={BOX[size()].h}
          of={edgeOf(BOX[size()], props.done ?? 0)}
        />
      }
    >
      {(state) => (
        <Ink
          testTag={props.testTag}
          label={label()}
          of={DRAWN[state()]}
          size={{ small: undefined, large: 16, home: 22 }[size()]}
          tone={TONE[state()]}
        />
      )}
    </Show>
  )
}

/**
 * One commit in an environment, drawn down a column: the "i" at the commit
 * that serves, its body going on at every older one, the edge of one on its
 * way, a small mark where it is missing.
 */
export function Block(props: { part: 'top' | 'stem' | ReleaseState; label: string; testTag?: string }) {
  return (
    <Show
      when={props.part === 'stem'}
      fallback={
        <Release
          testTag={props.testTag}
          size="large"
          state={props.part === 'top' ? 'live' : (props.part as ReleaseState)}
          label={props.label}
        />
      }
    >
      {/* The lines of this face touch: the body goes on without a gap. */}
      <Ink testTag={props.testTag} label={props.label} of="b/b" size={16} close />
    </Show>
  )
}

/** The "i" with its number beside it. */
export function ReleaseTag(props: { number: number; state: ReleaseState; testTag?: string }) {
  return (
    <Row gap={6} align="center" testTag={props.testTag} a11yLabel={`#${props.number} ${WORD[props.state]}`}>
      <Release state={props.state} label={null} />
      <Text role="codeSmall" tone={props.state === 'live' ? 'default' : 'muted'} maxLines={1}>
        {`#${props.number}`}
      </Text>
    </Row>
  )
}

/** The stages one after the other: how far a version has come. */
export function Stages(props: { done: number; of: number; label: string; testTag?: string }) {
  return (
    <Row gap={3} testTag={props.testTag} a11yLabel={props.label} visible={props.of > 0}>
      {Array.from({ length: props.of }, (_, i) => (
        <Meter
          weight={1}
          thickness={4}
          max={1}
          values={[props.done > i ? 1 : props.done === i ? 0.5 : 0]}
          tones={['secondary']}
        />
      ))}
    </Row>
  )
}
