/** What stands over a log in every view: whose it is, how it is told, how much of it, and what a person asked for. */

import {
  type Accessor,
  Chip,
  Column,
  createSignal,
  For,
  IconButton,
  onCleanup,
  Row,
  Segmented,
  Show,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import { WORD } from '../model/day'
import { isLive } from '../model/logs-read'
import { type LogPlace, numbered, type View } from './logplace'
import { How, room, StateMark, toneOf } from './parts'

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

/** `in`: the only layout with room for it. */
export const VIEWS: readonly {
  id: View
  name: string
  in?: 'fold' | 'desk'
}[] = [
  { id: 'said', name: 'In short' },
  { id: 'lines', name: 'Every line' },
  { id: 'lanes', name: 'Side by side', in: 'desk' },
  { id: 'both', name: 'Two versions', in: 'fold' },
]

/** The same first line as on the other tabs. A phone has the views at its foot: two rows of tabs would be one too many. */
export function Head(props: { place: LogPlace; views: readonly (typeof VIEWS)[number][]; onView: (v: View) => void }) {
  const p = () => props.place
  const phone = () => room() === 'phone'
  const state = () => p().world.state(p().env())
  return (
    <Row gap={12} align="center" padding={phone() ? [10, 16, 2, 16] : [14, 16, 6, 16]} testTag="log-head">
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
      {/* Two versions are told from the time each went live. */}
      <Show when={p().view() !== 'both'}>
        <WindowPick place={p()} />
      </Show>
    </Row>
  )
}

/** Words are asked for once the person stops typing. */
export function SearchField(props: { place: LogPlace; width?: number; onDone?: () => void }) {
  const [text, setText] = createSignal(props.place.filter().search)
  let soon: ReturnType<typeof setTimeout> | undefined
  onCleanup(() => clearTimeout(soon))
  const ask = (words: string) => {
    clearTimeout(soon)
    props.place.ask({ search: words.trim() })
  }
  return (
    <TextField
      testTag="search-field"
      width={props.width}
      weight={props.width === undefined ? 1 : undefined}
      value={text()}
      placeholder="Words, or a request’s id"
      leadingIcon="search"
      clearable
      autofocus={!!props.onDone}
      autocorrect={false}
      imeAction="search"
      onChange={(words: string) => {
        setText(words)
        clearTimeout(soon)
        soon = setTimeout(() => ask(words), 500)
      }}
      onSubmit={(words: string) => {
        ask(words)
        props.onDone?.()
      }}
    />
  )
}
/** A phone's: over what it takes the place of, until the words are sent. */
export const SearchRow = (props: { place: LogPlace; onDone: () => void }) => (
  <Row gap={4} align="center" padding={[8, 8, 0, 16]}>
    <SearchField place={props.place} onDone={props.onDone} />
    <IconButton
      testTag="search-close"
      icon="x"
      label="Don’t search"
      onPress={() => {
        props.place.ask({ search: '' })
        props.onDone()
      }}
    />
  </Row>
)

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
