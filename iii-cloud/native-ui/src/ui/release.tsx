/**
 * A version as the "i" of iii: a square dot over a square body, in the ink
 * and never in the color of a project. Solid where it serves, grey once
 * another took its place, only its edge while it is on its way, a red body
 * without its dot where it never went live.
 *
 * `Release` comes with catalogue 8: this file draws it from today's pieces,
 * and is the only one to change when it does. A solid one is two blocks of
 * the code face, one on the other: only letters have the ink of the theme and
 * square corners on every host, and they grow with the person's text. The
 * edge of one on its way is a picture (ui/ink.tsx).
 */

import { Meter, Row, Show, Text, type Tone } from '@iii-dev/native-ui'
import { BOX, edgeOf, type Size } from '../model/release'
import { Boxes } from './ink'

export type ReleaseState = 'live' | 'past' | 'coming' | 'missing' | 'failed'

const WORD: Record<ReleaseState, string> = {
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
const [DOT, BODY] = ['▃', '█']
const GLYPHS: Record<Exclude<ReleaseState, 'coming'>, string> = {
  live: `${DOT}\n${BODY}`,
  past: `${DOT}\n${BODY}`,
  // Without its dot: it never served.
  failed: ` \n${BODY}`,
  missing: '-',
}

export function Release(props: {
  state: ReleaseState
  size?: Size
  /** How much of its body is there, while it is on its way. */
  done?: number
  /** What a screen reader says; missing = the state's word. */
  label?: string
  testTag?: string
}) {
  const size = () => props.size ?? 'small'
  const label = () => props.label ?? WORD[props.state]
  return (
    <Show
      when={props.state !== 'coming' && props.state}
      fallback={
        <Boxes
          testTag={props.testTag}
          label={label()}
          color="grey"
          width={BOX[size()].w}
          height={BOX[size()].h}
          of={edgeOf(BOX[size()], props.done ?? 0)}
        />
      }
    >
      {(state) => (
        <Text
          testTag={props.testTag}
          a11yLabel={label()}
          role="codeSmall"
          size={{ small: undefined, large: 16, home: 22 }[size()]}
          tone={TONE[state()]}
        >
          {GLYPHS[state()]}
        </Text>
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
      <Text testTag={props.testTag} a11yLabel={props.label} role="micro" size={16} tone="default">
        {`${BODY}\n${BODY}`}
      </Text>
    </Show>
  )
}

/** The "i" with its number beside it. */
export function ReleaseTag(props: { number: number; state: ReleaseState; testTag?: string }) {
  return (
    <Row gap={6} align="center" testTag={props.testTag}>
      <Release state={props.state} />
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
