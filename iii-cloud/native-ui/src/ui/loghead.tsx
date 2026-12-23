/** What stands over a log in every view: whose it is, how it is told, how much of it, and what a person asked for. */

import {
  type Accessor,
  Chip,
  Column,
  For,
  IconButton,
  type JSX,
  Row,
  Segmented,
  Show,
  Text,
  TextField,
  Timestamp,
  untrack,
} from '@iii-dev/native-ui'
import { WORD } from '../model/day'
import { isLive } from '../model/logs-read'
import { type LogPlace, numbered, type View } from './logplace'
import { How, low, room, StateMark, toneOf } from './parts'

/** How much of it is told. */
const HOURS = [3, 24] as const
function WindowPick(props: { place: LogPlace }) {
  const w = () => props.place.window()
  return (
    <Show
      when={isLive(w())}
      fallback={
        <Row gap={4} align="center" testTag="window">
          <Timestamp at={(w() as { from: number }).from} style="time" role="code" />
          <Text role="small" tone="muted">
            to
          </Text>
          <Timestamp at={(w() as { to: number }).to} style="time" role="code" />
          <IconButton
            testTag="to-now"
            icon="x"
            size={28}
            label="The last hours instead"
            onPress={() => props.place.setWindow({ hours: 3 })}
          />
        </Row>
      }
    >
      <Segmented
        testTag="hours"
        compact
        width={128}
        options={HOURS.map((h) => `${h} h`)}
        selected={HOURS.indexOf((w() as { hours: 3 | 24 }).hours)}
        onSelect={(i: number) => props.place.setWindow({ hours: HOURS[i] ?? 3 })}
      />
    </Show>
  )
}

export const VIEWS: readonly { id: View; name: string }[] = [
  { id: 'said', name: 'In short' },
  { id: 'lines', name: 'Every line' },
  { id: 'lanes', name: 'Side by side' },
  { id: 'both', name: 'Two versions' },
]

/** The same first line as on the other tabs. A phone has the views at its foot: two rows of tabs would be one too many. */
export function Head(props: {
  place: LogPlace
  views: readonly (typeof VIEWS)[number][]
  onView: (v: View) => void
  /** Where it went wrong, on a page too low to draw the hours. */
  moves?: JSX.Element
  /** Something stands open beside it. */
  tight?: boolean
}) {
  const p = () => props.place
  const phone = () => room() === 'phone'
  const state = () => p().world.state(p().env())
  return (
    <Row
      gap={12}
      align="center"
      padding={low() ? [4, 16] : phone() ? [10, 16, 2, 16] : [14, 16, 6, 16]}
      testTag="log-head"
    >
      <Column weight={1}>
        <Show when={room() !== 'desk'} fallback={<How env={p().env()} hue={p().hue()} world={p().world} />}>
          {/* Since when is told by the first tab: here the hours share the line. */}
          <How env={p().env()} hue={p().hue()} world={p().world}>
            <StateMark state={state()} />
            <Text role="smallStrong" tone={toneOf(state())} maxLines={1}>
              {WORD[state()]}
            </Text>
          </How>
        </Show>
      </Column>
      <Show when={!phone() && props.views.length > 1}>
        <Segmented
          testTag="view"
          compact
          width={104 * props.views.length}
          options={props.views.map((v) => v.name)}
          selected={props.views.findIndex((v) => v.id === p().view())}
          onSelect={(i: number) => props.onView(props.views[i]?.id ?? 'lines')}
        />
      </Show>
      {props.moves}
      {/* Two versions are told from the time each went live. */}
      <Show when={p().view() !== 'both' && !props.tight}>
        <WindowPick place={p()} />
      </Show>
    </Row>
  )
}

/** The words are kept by the place: a page that is turned takes them along. */
export function SearchField(props: { place: LogPlace; weight?: number }) {
  const p = () => props.place
  return (
    <TextField
      testTag="search-field"
      weight={props.weight ?? 1}
      value={p().words()}
      placeholder="Words, or a request’s id"
      leadingIcon="search"
      clearable
      // Only a phone's appears because somebody asked for it.
      autofocus={untrack(room) === 'phone'}
      autocorrect={false}
      imeAction="search"
      onChange={(words: string) => p().type(words)}
      onSubmit={(words: string) => {
        p().type(words)
        p().send()
      }}
    />
  )
}

/** What the log was narrowed to; a tap lets go of it. */
export function Narrowed(props: {
  place: LogPlace
  /** Those another piece in sight already shows. */
  but?: readonly ('words' | 'worker' | 'problems')[]
}) {
  const p = () => props.place
  const shown = (): {
    id: string
    text: string
    says: string
    drop: () => void
  }[] => {
    const f = p().filter()
    const has = (id: 'words' | 'worker' | 'problems') => !props.but?.includes(id)
    return [
      ...(f.version
        ? [
            {
              id: 'version',
              text: `Only ${numbered(p(), f.version)}`,
              says: `Only the lines of ${numbered(p(), f.version)}. Show every version`,
              drop: () => p().ask({ version: null }),
            },
          ]
        : []),
      ...(f.search && has('words')
        ? [
            {
              id: 'words',
              text: `“${f.search.slice(0, 40)}”`,
              says: `Only what has ${f.search}. Show everything`,
              drop: () => p().ask({ search: '' }),
            },
          ]
        : []),
      ...(f.worker !== null && has('worker')
        ? [
            {
              id: 'only-voice',
              text: `Only ${f.worker}`,
              says: `Only ${f.worker}. Show every voice`,
              drop: () => p().ask({ worker: null }),
            },
          ]
        : []),
      ...(f.problems && has('problems')
        ? [
            {
              id: 'only-problems',
              text: 'Only problems',
              says: 'Only problems. Show everything',
              drop: () => p().ask({ problems: false }),
            },
          ]
        : []),
    ]
  }
  return (
    <For each={shown().map((x) => x.id)}>
      {(id) => {
        const it: Accessor<ReturnType<typeof shown>[number] | undefined> = () => shown().find((x) => x.id === id)
        return (
          <Chip
            testTag={id}
            text={it()?.text ?? ''}
            icon="x"
            selected
            a11yLabel={it()?.says}
            onPress={() => it()?.drop()}
          />
        )
      }}
    </For>
  )
}
