import { ArrowRight } from '@iii-workers/icons'
import { GROUPS } from '@/lib/catalog'
import { LOOK } from '@/lib/look'
import { THUMB_CLOCK, thumbOf } from '@/lib/thumbs'
import { Figure } from './figure'
import { SiteLink } from './site-link'
import { Thumb } from './thumb'

/** The groups of components as a wall of cards: each in its colour, with one of its components drawn. */
export function Wall() {
  return (
    <ul className="wall">
      {GROUPS.map((g) => {
        const look = LOOK[g.id]
        const thumb = look ? thumbOf(look.shows) : undefined
        if (!look || !thumb) return null
        const Icon = look.icon
        return (
          <li key={g.id} className={`wall-card h-${look.hue}`} data-double={g.id === 'data' || undefined}>
            <div className="wall-words">
              <Icon size={24} aria-hidden />
              <h3>
                <SiteLink href={`/catalog#group-${g.id}`}>{g.title}</SiteLink>
              </h3>
              <p>{look.verb}</p>
              <span className="wall-count">{g.types.length}</span>
            </div>
            <div className="wall-scene nui-root" aria-hidden inert>
              <Thumb tree={thumb.tree} place={thumb.place} clock={THUMB_CLOCK} wide={look.shows === 'ListDetail'} />
            </div>
          </li>
        )
      })}
      <li className="wall-card wall-more">
        <SiteLink href="/catalog">
          <span className="wall-crowd" aria-hidden>
            {[34, 58, 24, 46, 30].map((stem, i) => (
              <Figure key={stem} u={18} stem={stem} asleep={i !== 1} delay={i * 0.7} />
            ))}
          </span>
          <span>
            See them all
            <ArrowRight size={18} aria-hidden />
          </span>
        </SiteLink>
      </li>
    </ul>
  )
}
