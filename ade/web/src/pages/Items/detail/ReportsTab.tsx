// From T3 Code (MIT), see ade/NOTICE.
import { AppWindow, ChevronRight, FileText } from '@iii-workers/icons'
import { useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import { problemOf } from '../api/calls'
import { useReport } from '../api/reports'
import { MetaLine, PersonLabel } from '../list/presentation'
import type { ReportCard } from '../types'
import { Ago } from './Ago'
import { useItemActions } from './item-actions'
import { SaidText } from './SaidText'
import { ServiceLink } from './ServiceLink'

const some = (count: number, one: string) =>
  `${count} ${one}${count === 1 ? '' : 's'}`

function ReportText({ card, visible }: { card: ReportCard; visible: boolean }) {
  const { worker, answer } = useItemActions()
  const { data, error, isFetching, refetch } = useReport(
    worker,
    answer.item.id,
    card,
    visible,
  )
  const again = (
    <Pressable
      className="underline"
      disabled={isFetching}
      onClick={() => void refetch()}
    >
      Try again
    </Pressable>
  )
  if (data) {
    const old = error ? problemOf(error) : data.late?.problem
    return (
      <>
        {old ? (
          <p role="alert" className="text-xs text-warn-strong">
            This may be old: {old.message} {again}
          </p>
        ) : null}
        {data.text ? (
          <SaidText text={data.text} url={card.url} />
        ) : (
          <p className="text-xs text-ink-faint">It has no text.</p>
        )}
      </>
    )
  }
  if (!error || isFetching)
    return (
      <p role="status" className="text-xs text-ink-faint">
        Loading…
      </p>
    )
  return (
    <p role="alert" className="text-xs text-alert">
      It couldn't be loaded. {problemOf(error).message} {again}
    </p>
  )
}

function Report({
  card,
  open,
  visible,
  onToggle,
}: {
  card: ReportCard
  open: boolean
  visible: boolean
  onToggle: () => void
}) {
  const { service } = useItemActions()
  const isPage = card.kind === 'page'
  const Icon = isPage ? AppWindow : FileText
  const media = [
    card.pictures ? some(card.pictures, 'picture') : '',
    card.videos ? some(card.videos, 'video') : '',
  ].filter(Boolean)
  return (
    <section aria-label={card.name} className="border-b border-border py-1">
      <Pressable
        aria-expanded={open}
        className="flex w-full items-start gap-3 rounded-md px-2 py-2 text-left hover:bg-surface-hover"
        onClick={onToggle}
      >
        <Icon aria-hidden className="mt-0.5 size-4 shrink-0 text-ink-faint" />
        <span className="min-w-0 flex-1 space-y-0.5">
          <span
            dir="auto"
            className="block text-sm font-medium text-ink wrap-anywhere"
          >
            {card.name}
          </span>
          <MetaLine className="flex-wrap text-xs text-ink-faint">
            <PersonLabel person={card.by} />
            <Ago at={card.updated_at} />
            {card.behind ? (
              <span className="text-warn-strong">
                {some(card.behind, 'commit')} since
              </span>
            ) : null}
            {media.length > 0 ? <span>{media.join(', ')}</span> : null}
          </MetaLine>
          {!open && card.excerpt ? (
            <span dir="auto" className="block truncate text-xs text-ink-faint">
              {card.excerpt}
            </span>
          ) : null}
        </span>
        <ChevronRight
          aria-hidden
          className={cn(
            'mt-0.5 size-4 shrink-0 text-ink-faint transition-transform motion-reduce:transition-none',
            open && 'rotate-90',
          )}
        />
      </Pressable>
      {open ? (
        <div className="space-y-3 px-2 pt-1 pb-3">
          {isPage ? (
            <p className="text-xs text-ink-faint">
              It is a page of its own, made by whoever attached it.
            </p>
          ) : (
            <ReportText card={card} visible={visible} />
          )}
          <ServiceLink url={card.url} size="xs" variant="secondary">
            Open on {service}
          </ServiceLink>
        </div>
      ) : null}
    </section>
  )
}

/** The reports attached to a pull request; one is open at a time. */
export function ReportsTab({
  reports,
  trouble,
  visible,
}: {
  reports: readonly ReportCard[]
  /** That they couldn't be read, not all of them, or a while ago. */
  trouble: string | null
  visible: boolean
}) {
  const [open, setOpen] = useState<string | null>(null)
  return (
    <div className="mx-auto w-full max-w-3xl px-4 py-2">
      {trouble ? (
        <p role="alert" className="py-2 text-xs text-alert">
          {trouble}
        </p>
      ) : reports.length === 0 ? (
        <p className="py-2 text-xs text-ink-faint">Nothing is attached.</p>
      ) : null}
      {reports.map((card) => (
        <Report
          key={card.report}
          card={card}
          open={open === card.report}
          visible={visible}
          onToggle={() => setOpen(open === card.report ? null : card.report)}
        />
      ))}
    </div>
  )
}
