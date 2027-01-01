/** Cards of the person's other workers, as they were when they were sent: a ticket, a pull request, rows. */

import { IconButton } from '@iii-dev/console-ui'
import {
  Blocks,
  CircleCheck,
  CircleDashed,
  CircleX,
  Database,
  GitPullRequest,
  HardDrive,
  SquareKanban,
  User,
  X,
} from '@iii-workers/icons'
import type { ComponentType, CSSProperties, ReactNode } from 'react'
import type { Thing, ThingKind } from './api'
import { Figure } from './figure'
import { useScreen } from './screen'
import { shortNames } from './short'
import { assigned, checked, lanesNear, leadsTo, lookOf, named, partOf } from './thing'

const ICONS: Record<ThingKind['kind'], ComponentType<{ size?: number }>> = {
  ticket: SquareKanban,
  pull: GitPullRequest,
  file: HardDrive,
  rows: Database,
}

/** The glyph of a kind on its colour. `dark`: as in a menu, where it is dark in both themes. */
export function KindTile({ kind, dark, size }: { kind: string; dark?: boolean; size?: 'sm' }) {
  const look = lookOf(kind)
  const Icon = look ? ICONS[kind as ThingKind['kind']] : Blocks
  return (
    <span aria-hidden className="tc-kind" data-dark={dark ? '' : undefined} data-of={look?.hue} data-size={size}>
      <Icon size={16} />
    </span>
  )
}

/** How many lanes there are, and which of them has the ticket: on a wide card, and on a narrow one. */
const inRoom = (name: string, at: number, [from, to]: [number, number]) => ({
  [`--tc-lanes-${name}`]: to - from + 1,
  [`--tc-at-${name}`]: at - from,
})

function Ticket({ thing }: { thing: Thing }) {
  const { people } = useScreen()
  const who = assigned(thing.text)
  const known = people.find((p) => p.name === who)
  const at = thing.lanes.indexOf(thing.state)
  const wide = lanesNear(at, thing.lanes.length, 5)
  const few = lanesNear(at, thing.lanes.length, 3)
  return (
    <>
      <Top kind="ticket" name="Kanban" right={<span className="tc-thing__key">{thing.key}</span>} />
      {at < 0 ? (
        <Plain thing={thing} />
      ) : (
        <div className="tc-lanes-room">
          <div className="tc-lanes" style={{ ...inRoom('wide', at, wide), ...inRoom('few', at, few) } as CSSProperties}>
            {thing.lanes.map((lane, i) => (
              <span
                data-far={i < wide[0] || i > wide[1] ? 'always' : i < few[0] || i > few[1] ? '' : undefined}
                data-on={i === at ? '' : undefined}
                key={lane}
              >
                <span>{lane}</span>
              </span>
            ))}
            <span className="tc-lanes__ticket" data-hue="indigo">
              <b dir="auto" title={thing.title}>
                <span>{thing.title}</span>
              </b>
              <span>
                {who ? (
                  <>
                    <User size={16} />
                    <span>{known ? (shortNames(people).get(known.name) ?? known.display_name) : who}</span>
                  </>
                ) : (
                  <span>Nobody</span>
                )}
              </span>
            </span>
          </div>
        </div>
      )}
    </>
  )
}

/** So many checks have a figure of their own; those that did not pass come first. */
const MOST_CHECKS = 5
const TALL = [22, 34, 46, 28, 38]
const STATES: Record<string, ComponentType<{ size?: number }>> = {
  Merged: CircleCheck,
  Closed: CircleX,
  Draft: CircleDashed,
}

function Pull({ thing }: { thing: Thing }) {
  const State = STATES[thing.state] ?? GitPullRequest
  const repo = thing.id.split('#')[0]
  const words = checked(thing.marks)
  return (
    <>
      <div className="tc-thing__head">
        <span className="tc-thing__of">
          <GitPullRequest size={16} />
          <span>{repo}</span>
          <span className="tc-thing__key">{thing.key}</span>
        </span>
        <h3 dir="auto">{thing.title}</h3>
        {thing.text ? <p>{thing.text}</p> : null}
      </div>
      {thing.marks.length > 0 ? (
        <ul className="tc-checks">
          {thing.marks.slice(0, MOST_CHECKS).map((mark, i) => (
            <li key={mark.name} title={`${mark.name}: ${SAYS[mark.tone]}`}>
              <Figure hollow={mark.tone !== 'success'} tall={TALL[i]} />
              <span>{mark.name}</span>
              <span className="tc-unseen">{SAYS[mark.tone]}</span>
            </li>
          ))}
        </ul>
      ) : null}
      <p className="tc-thing__foot">
        <State size={18} />
        <b>{thing.state}</b>
        {words ? <span>{words}</span> : null}
      </p>
    </>
  )
}
const SAYS = { success: 'passed', danger: 'failed', warning: 'still running', info: 'told', neutral: 'did not run' }

function Rows({ thing }: { thing: Thing }) {
  return (
    <>
      <Top kind="rows" name={thing.title} right={thing.text ? <span>{thing.text.replace(/\.$/, '')}</span> : null} />
      <table className="tc-bars" data-hue="fuchsia">
        <tbody>
          {thing.rows.map((row, i) => (
            <tr key={i}>
              <th scope="row" title={row.name}>
                {row.name}
              </th>
              <td aria-hidden>
                <i style={{ width: `${partOf(row.value, thing.rows)}%` }} />
              </td>
              <td title={row.shown}>{row.shown}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </>
  )
}

function Top({ kind, name, right }: { kind: string; name: string; right: ReactNode }) {
  return (
    <div className="tc-thing__top">
      <KindTile kind={kind} size="sm" />
      <b title={name}>{name}</b>
      {right}
    </div>
  )
}

/** Its words alone: for a kind that this page does not know, and a ticket in no lane. */
function Plain({ thing }: { thing: Thing }) {
  return (
    <div className="tc-thing__plain">
      <b dir="auto">{thing.title}</b>
      {[thing.state, thing.text].filter(Boolean).map((words) => (
        <span key={words}>{words}</span>
      ))}
    </div>
  )
}

const Inside = ({ thing }: { thing: Thing }) =>
  thing.kind === 'ticket' ? (
    <Ticket thing={thing} />
  ) : thing.kind === 'pull' ? (
    <Pull thing={thing} />
  ) : thing.kind === 'rows' && thing.rows.length > 0 ? (
    <Rows thing={thing} />
  ) : (
    <>
      <Top
        kind={thing.kind}
        name={lookOf(thing.kind)?.worker ?? 'From another worker'}
        right={thing.key ? <span className="tc-thing__key">{thing.key}</span> : null}
      />
      <Plain thing={thing} />
    </>
  )

/** On its own colour, and not on the card's. */
const looksLike = (thing: Thing) => (thing.kind === 'pull' ? { 'data-hue': 'blue' } : {})

/** One in a conversation. The whole of it leads to where it is from. */
export function ThingCard({ thing }: { thing: Thing }) {
  const to = leadsTo(thing.url, window.location.href)
  return to ? (
    <a
      aria-label={named(thing)}
      className="tc-plate tc-thing"
      href={to}
      rel="noopener noreferrer"
      target="_blank"
      title="Open it"
      {...looksLike(thing)}
    >
      <Inside thing={thing} />
    </a>
  ) : (
    <article aria-label={named(thing)} className="tc-plate tc-thing" {...looksLike(thing)}>
      <Inside thing={thing} />
    </article>
  )
}

export const ThingCards = ({ things }: { things: readonly Thing[] }) =>
  things.map((thing) => <ThingCard key={`${thing.kind} ${thing.id}`} thing={thing} />)

/** Those in the field: one as it will be seen, several by their names, so that the field stays a field. */
export function FieldThings({
  things,
  small,
  onOut,
}: {
  things: readonly Thing[]
  small: boolean
  onOut: (thing: Thing) => void
}) {
  const [only] = things
  if (!only) return null
  if (things.length === 1 && !small)
    return (
      <section aria-label={named(only)} className="tc-field-card">
        <div className="tc-plate tc-thing" {...looksLike(only)}>
          <Inside thing={only} />
        </div>
        <IconButton
          className="tc-field-card__out"
          data-on-hue={only.kind === 'pull' ? '' : undefined}
          label={`Take ${only.key || only.title} out`}
          onClick={() => onOut(only)}
          type="button"
        >
          <X size={16} />
        </IconButton>
      </section>
    )
  return (
    <ul className="tc-uploads tc-uploads--things">
      {things.map((thing) => (
        <li className="tc-upload" key={`${thing.kind} ${thing.id}`}>
          <span className="tc-upload__picture">
            <KindTile kind={thing.kind} />
          </span>
          <span className="tc-upload__about">
            <span className="tc-upload__name" title={thing.title}>
              {thing.title}
            </span>
            <span className="tc-upload__state">{[thing.key, thing.state].filter(Boolean).join(', ') || 'Rows'}</span>
          </span>
          <IconButton
            label={`Take ${thing.key || thing.title} out`}
            onClick={() => onOut(thing)}
            size="xs"
            type="button"
          >
            <X size={16} />
          </IconButton>
        </li>
      ))}
    </ul>
  )
}
