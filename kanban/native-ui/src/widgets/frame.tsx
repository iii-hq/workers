/** What the widgets share: which project one is about, the frame, and the words for what there isn't. */

import {
  type Accessor,
  Column,
  createEffect,
  createList,
  Icon,
  type IconName,
  type JSX,
  type JsonObject,
  type ListSource,
  param,
  Show,
  Spinner,
  Text,
  type Tone,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import type { View } from '../choices'
import { lasting } from '../format'
import { type Seen, useArchived, useOverview } from '../home'
import type { Overview, ProjectRow } from '../overview'
import type { Health } from '../progress'
import { now } from '../state'

/** The first choice of a form: about none in particular (kanban/src/choices.rs). */
export const ANY = 'any'
export const ABOUT = { project: param.from('kanban::project::options', { label: 'Project', default: ANY }) }

/**
 * An app says how large a widget's body is in whole dp, the nearest: there may be half a one less. What has to fit side by
 * side, or a row a List would leave out, counts on this much less, or the last of them goes.
 */
export const SPARE = 1

/** A widget and the project it is about: `''` for all of them. */
export function useHome() {
  const w = useWidget()
  const id = () => {
    const { project } = w.params() as { project?: string }
    return !project || project === ANY ? '' : project
  }
  const read = useOverview(id)
  const project = () => (id() ? read.answer()?.projects.find((p) => p.id === id()) : undefined)
  const archived = useArchived(() => id() || null)
  const there = () => !archived() && (!id() || !!project())
  return {
    seen: {
      ...read,
      answer: () => (there() ? read.answer() : undefined),
      gone: () => read.gone() || (!!read.answer() && !there()),
      archived,
    },
    id,
    size: w.size,
    /** Under the header, in dp. */
    w: () => w.box().w,
    h: () => w.box().h,
    project,
  }
}

export const worksOf = (o: Overview): ProjectRow[] => o.projects.filter((p) => !p.run)

/** Where the app opens (door.ts). */
export const at = (project: string, view: View = 'pulse', milestone?: string): JsonObject => ({
  view,
  ...(project && { project }),
  ...(milestone && { milestone }),
})

/** The rows of a List. */
export function listOf<T extends { key: string }>(rows: () => readonly T[]): ListSource<T> {
  const list = createList<T>({ key: 'key' })
  createEffect(() => list.set(rows()))
  return list
}

/** A sign and a few words, where there is nothing to draw. */
export const Say = (props: { tag: string; words: string; icon?: IconName; tone?: Tone }) => (
  <Column weight={1} align="center" justify="center" gap={6}>
    <Show when={props.icon}>
      {(icon: () => IconName) => <Icon name={icon()} size={20} tone={props.tone ?? 'muted'} />}
    </Show>
    <Text testTag={props.tag} role="small" tone="muted" align="center" maxLines={3}>
      {props.words}
    </Text>
  </Column>
)

export const Reading = () => (
  <Column weight={1} align="center" justify="center">
    <Spinner testTag="reading" />
  </Column>
)

/** One answer for whatever a widget is about in a project that is archived. */
export const putAway = (name: string | null | undefined) => (name ? `${name} is archived` : null)

/** The frame: what it tells, or why it can't; and how old that is when it can't be read any more. */
export function Frame(props: {
  tag: string
  seen: Seen
  title?: string
  subtitle?: string
  badge?: string
  tone?: Tone
  /** The app's page a touch opens, the first one unless it says another. */
  open?: string
  to: JsonObject
  children: (answer: Accessor<Overview>) => JSX.Element
}) {
  const there = () => !!props.seen.answer()
  const old = () => {
    const since = props.seen.since()
    return since === null ? undefined : `${lasting(now() - since)} old`
  }
  return (
    <Widget
      testTag={props.tag}
      title={there() ? props.title : undefined}
      subtitle={there() ? props.subtitle : undefined}
      badge={there() ? (old() ?? props.badge) : undefined}
      tone={there() && !old() ? props.tone : undefined}
      open={there() ? (props.open ?? 'root') : 'root'}
      openParams={there() ? props.to : undefined}
    >
      <Show
        when={props.seen.answer()}
        fallback={
          <Show
            when={putAway(props.seen.archived?.()) ?? (props.seen.gone() ? 'This project is gone' : props.seen.why())}
            fallback={<Reading />}
          >
            {(why: () => string) => <Say tag="in-the-way" words={why()} />}
          </Show>
        }
      >
        {props.children}
      </Show>
    </Widget>
  )
}

/** Late is amber words in the head: the tone that would tint the frame too is for what can't wait. */
export const badgeTone = (tone: Tone): Tone => (tone === 'attention' ? 'warning' : tone === 'muted' ? 'default' : tone)

/** How it goes in a few letters, beside its sign: `2d`, and which way it is the sign that says. */
export const briefly = ({ text }: Health, off: number | null): string =>
  off
    ? `${Math.abs(off)}d`
    : text === 'No open milestone'
      ? 'None open'
      : text.includes('milestone')
        ? 'No date'
        : text.replace(/^(Done|Quiet) .*/, '$1').replace(' yet', '')

/** What there is room for in one cell. */
export const shortly = ({ text, short }: Health): string => short ?? text

export const FIRST = 'Give it a first milestone and it gets a date'
