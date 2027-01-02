import Link from 'next/link'
import {
  catalog,
  handlerName,
  type PropSpec,
  SINCE,
  SUMMARY,
  sinceOf,
  slotProp,
  slugOf,
  type TypeSpec,
} from '@/lib/catalog'
import { THUMB_CLOCK, thumbOf } from '@/lib/thumbs'
import { Thumb } from './thumb'

/** How many of a type's own props a card lists before "+N more". */
const MAX_PROPS = 5

/** A prop's type, short: the enum's name (`textRole`), `dp`, `string[]`… */
function shortType(p: PropSpec): string {
  switch (p.type) {
    case 'enum':
      return p.enum ?? 'enum'
    case 'strings':
      return 'string[]'
    case 'textWrite':
      return 'string'
    case 'icon':
      return 'IconName'
    case 'json':
      return 'JSON'
    default:
      return p.type
  }
}

/** A prop's default, short, or null when it has none worth saying. */
function shortDefault(p: PropSpec): string | null {
  const d = p.default
  // A text field's value is the host's [text, revision] pair: its default says nothing to a reader.
  if (d === null || d === undefined || d === '' || p.type === 'textWrite') return null
  if (p.type === 'enum' && typeof d === 'number') return catalog.enums[p.enum ?? '']?.[d] ?? String(d)
  return typeof d === 'string' ? d : JSON.stringify(d)
}

/** What a later catalogue added to an older type, one pill per version: `anchor +1 · 3`. */
function laterAdditions(type: string): { label: string; version: number }[] {
  const since = sinceOf(type)
  const byVersion = new Map<number, string[]>()
  for (const [key, version] of Object.entries(SINCE)) {
    if (!key.startsWith(`${type}.`) || version <= since) continue
    const name = key.slice(type.length + 1)
    byVersion.set(version, [...(byVersion.get(version) ?? []), name])
  }
  return [...byVersion]
    .sort((a, b) => a[0] - b[0])
    .map(([version, names]) => ({
      version,
      label: `${names[0]}${names.length > 1 ? ` +${names.length - 1}` : ''} · ${version}`,
    }))
}

/** Words a search can find a component by: its name, group, summary, props and events. */
export function keywordsOf(type: TypeSpec, group: string): string {
  return [type.name, group, SUMMARY[type.name] ?? '', ...type.props.map((p) => p.name), ...type.events]
    .join(' ')
    .toLowerCase()
}

/**
 * A component's card in the catalogue: its name (the link to its page), tag and catalogue, its picture, what it
 * is for, its main props and its events and slots. `compact` keeps the name, the picture and the summary.
 */
export function SpecCard({ type, compact }: { type: TypeSpec; compact?: boolean }) {
  const since = sinceOf(type.name)
  const thumb = thumbOf(type.name)
  const props = type.props.slice(0, MAX_PROPS)
  const more = type.props.length - props.length
  const slots = type.slots.map(slotProp)
  return (
    <article className="spec-card" data-compact={compact || undefined}>
      <header className="spec-head">
        <Link href={`/${slugOf(type.name)}`} className="spec-name" prefetch={false}>
          {type.name}
        </Link>
        <span className="spec-tag" title={`Wire tag ${type.tag}`}>
          {type.tag}
        </span>
        <span className="spec-since" data-new={since > 1 || undefined} title={`Added in catalogue ${since}`}>
          cat. {since}
        </span>
        {compact
          ? null
          : laterAdditions(type.name).map((a) => (
              <span key={a.version} className="spec-since" data-new title={`Added in catalogue ${a.version}`}>
                {a.label}
              </span>
            ))}
      </header>
      <div className="spec-pane nui-root" aria-hidden>
        {thumb ? (
          <Thumb tree={thumb.tree} place={thumb.place} clock={THUMB_CLOCK} wide={type.name === 'ListDetail'} />
        ) : null}
      </div>
      <p className="spec-summary">{SUMMARY[type.name]}</p>
      {compact ? null : (
        <>
          {props.length ? (
            <dl className="spec-props">
              {props.map((p) => {
                const d = shortDefault(p)
                return (
                  <div key={p.name} className="spec-prop">
                    <dt>{p.name}</dt>
                    <dd>
                      {shortType(p)}
                      {d === null ? null : <span className="spec-default"> · {d}</span>}
                    </dd>
                  </div>
                )
              })}
              {more > 0 ? (
                <div className="spec-prop spec-more">
                  <dt>+{more} more</dt>
                  <dd />
                </div>
              ) : null}
            </dl>
          ) : (
            <p className="spec-props-none">No props of its own: the common ones (padding, weight, width…).</p>
          )}
          <footer className="spec-foot">
            <span>
              <b>Events</b> {type.events.length ? type.events.map((e) => handlerName(e, type)).join(', ') : 'none'}
            </span>
            {slots.length ? (
              <span>
                <b>Slots</b> {slots.join(', ')}
              </span>
            ) : null}
          </footer>
        </>
      )}
    </article>
  )
}
