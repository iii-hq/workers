/**
 * The first screen's pieces (design/revisao.md §2.1): the state ring, the
 * projects strip with the person's other machines at its end, and the counts.
 */

import { Skeleton } from '@iii-dev/console-ui'
import { ExternalLink, Laptop } from '@iii-workers/icons'
import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import { type CountWord, chipsThatFit, moreChips, type OthersChip, type ProjectChip, ringSegments, type StateCounts } from './first'
import { useWidth } from './media'

/** A square mark whose border is the states of its work, clockwise from the top. The words are the caller's. */
export function StateRing({ counts, children, badge }: { counts: StateCounts; children: React.ReactNode; badge?: ProjectChip['badge'] }) {
  return (
    <span className="cp-fs-ring" aria-hidden="true">
      {/* lint-allow no-inline-svg: the states drawn as a ring, not an icon */}
      <svg viewBox="0 0 36 36">
        <rect x="2" y="2" width="32" height="32" rx="10" />
        {ringSegments(counts).map((s) => (
          <rect key={s.kind} className={`is-${s.kind}`} x="2" y="2" width="32" height="32" rx="10" pathLength={100} strokeDasharray={s.length >= 100 ? undefined : `${s.length} ${100 - s.length}`} strokeDashoffset={-s.from} />
        ))}
      </svg>
      <b>{children}</b>
      {badge && <em className={badge.tone === 'alert' ? 'is-alert' : undefined}>{badge.n}</em>}
    </span>
  )
}

const GAP = 8
/** Room kept for "+n idle" while the strip measures itself. */
const MORE_WIDTH = 84

export interface ProjectsStripProps {
  chips: ProjectChip[]
  selectedId: string | null
  /** A second click on the chosen project clears it. */
  onSelect: (id: string | null) => void
  others: { chip: OthersChip; href: string | null } | null
  /** Signed out of iii cloud: the chip leads to where to sign in. */
  onSignIn?: () => void
  /** One row that scrolls sideways. */
  phone: boolean
}

export function ProjectsStrip({ chips, selectedId, onSelect, others, onSignIn, phone }: ProjectsStripProps) {
  const { ref: widthRef, width } = useWidth()
  const row = useRef<HTMLDivElement | null>(null)
  const [open, setOpen] = useState(false)
  const [fit, setFit] = useState<number | null>(null)
  const signature = chips.map((c) => `${c.name}|${c.spend}`).join('\n')
  const end = others ? `${others.chip.name}|${others.chip.sub}` : onSignIn ? 'sign-in' : ''
  // Measure with every chip in the row, then keep the ones that fit: both before the browser paints.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the names and the width are what changes the measure
  useLayoutEffect(() => setFit(null), [signature, end, width, phone, open])
  useLayoutEffect(() => {
    if (fit != null || phone || open || !row.current || width === 0) return
    const widths = [...row.current.querySelectorAll<HTMLElement>('[data-chip]')].map((el) => el.offsetWidth)
    const last = row.current.querySelector<HTMLElement>('[data-others]')
    setFit(chipsThatFit(widths, width - (last ? last.offsetWidth + GAP : 0), GAP, MORE_WIDTH))
  }, [fit, phone, open, width])
  // The chosen project is always in sight, whatever its place.
  const ordered = useMemo(() => {
    const at = chips.findIndex((c) => c.id === selectedId)
    return fit == null || phone || open || at < fit || fit === 0 ? chips : [...chips.slice(0, fit - 1), chips[at] as ProjectChip, ...chips.filter((_, i) => i >= fit - 1 && i !== at)]
  }, [chips, selectedId, fit, phone, open])
  const shown = phone || open || fit == null ? ordered : ordered.slice(0, fit)
  const more = moreChips(ordered.slice(shown.length))
  if (chips.length === 0 && !others && !onSignIn) return null
  return (
    <div
      className={`cp-fs-strip ${phone ? 'is-phone' : ''} ${open ? 'is-open' : ''}`}
      role="group"
      aria-label="Your projects"
      ref={(el) => {
        row.current = el
        widthRef(el)
      }}
    >
      {shown.map((c) => (
        <button key={c.id} type="button" data-chip="" className="cp-fs-chip" aria-pressed={selectedId === c.id} aria-label={c.label} onClick={() => onSelect(selectedId === c.id ? null : c.id)}>
          <StateRing counts={c.counts} badge={c.badge}>
            {c.letter}
          </StateRing>
          <span className="cp-fs-chip-x">
            <span className="cp-fs-chip-n">{c.name}</span>
            <span className="cp-fs-chip-m">{c.spend}</span>
          </span>
        </button>
      ))}
      {shown.length < chips.length && (
        <button type="button" className="cp-fs-chip is-more" aria-label={more.label} onClick={() => setOpen(true)}>
          {more.text}
        </button>
      )}
      {open && !phone && (
        <button type="button" className="cp-fs-chip is-more" onClick={() => setOpen(false)}>
          Show less
        </button>
      )}
      {others ? <OthersLink {...others} /> : onSignIn && <SignInChip onSignIn={onSignIn} />}
    </div>
  )
}

function OthersLink({ chip, href }: { chip: OthersChip; href: string | null }) {
  const inner = (
    <>
      <span className="cp-fs-ring is-machine" aria-hidden="true">
        <Laptop size={16} />
        {chip.waiting > 0 && <em>{chip.waiting}</em>}
      </span>
      <span className="cp-fs-chip-x">
        <span className="cp-fs-chip-n">{chip.name}</span>
        <span className="cp-fs-chip-m is-words">{chip.sub}</span>
      </span>
      {href && <ExternalLink size={16} aria-hidden="true" />}
    </>
  )
  const cls = `cp-fs-chip is-others ${chip.offline ? 'is-offline' : ''}`
  return href ? (
    <a data-others="" className={cls} href={href} target="_blank" rel="noreferrer" aria-label={chip.label}>
      {inner}
    </a>
  ) : (
    <span data-others="" className={cls} role="note" aria-label={chip.label}>
      {inner}
    </span>
  )
}

function SignInChip({ onSignIn }: { onSignIn: () => void }) {
  return (
    <button type="button" data-others="" className="cp-fs-chip is-others" onClick={onSignIn}>
      <span className="cp-fs-ring is-machine" aria-hidden="true">
        <Laptop size={16} />
      </span>
      <span className="cp-fs-chip-x">
        <span className="cp-fs-chip-n">Other machines</span>
        <span className="cp-fs-chip-m is-words">Sign in to iii cloud</span>
      </span>
    </button>
  )
}

export function StripSkeleton({ phone }: { phone: boolean }) {
  return (
    <div className={`cp-fs-strip ${phone ? 'is-phone' : ''}`} aria-hidden="true">
      {[132, 124, 140, 128].map((width) => (
        <Skeleton key={width} className="cp-fs-chip is-skeleton" style={{ width }} />
      ))}
    </div>
  )
}

/** "n running · n stuck · n idle · n outside iii". */
export function Counts({ words }: { words: CountWord[] }) {
  return (
    <p className="cp-fs-counts" aria-live="polite">
      {words.map((w) => (
        <span key={w.id}>
          <i className={`is-${w.id}`} aria-hidden="true" />
          <b>{w.n}</b> {w.word}
        </span>
      ))}
    </p>
  )
}
