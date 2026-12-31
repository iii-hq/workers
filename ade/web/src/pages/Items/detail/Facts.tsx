// From T3 Code (MIT), see ade/NOTICE.
import { Flag, GitMerge, Tag, UserPlus, Users } from '@iii-workers/icons'
import { cn } from '@/lib/utils'
import { Hint } from '../list/hint'
import {
  LabelChip,
  PersonLabel,
  reviewLook,
  StateGlyph,
} from '../list/presentation'
import { waitsFor } from '../list/rows'
import type { ItemAnswer, TiedItem } from '../types'
import { isQueued } from './allowed-actions'
import { useItemActions } from './item-actions'
import { MetaRow, None, Section } from './Section'
import { webUrl } from './ServiceLink'
import { MilestonePicker, SetPicker } from './SetPicker'
import { verdictOf } from './talk-order'

/** Whether it can go in, never `conflict` while that is being worked out. */
export function mergeWords(answer: ItemAnswer): string | null {
  const { item } = answer
  const { category } = item.state
  if (!item.merge || (category !== 'open' && category !== 'draft')) return null
  switch (item.merge.state) {
    case 'ready':
      return 'Can be merged'
    case 'conflict':
      return `Conflicts with ${item.branch?.base ?? 'its base'}`
    case 'waiting':
      return waitsFor(item, isQueued(answer))
    case 'blocked':
      return "Can't be merged yet"
    case 'unknown':
      return 'Being checked'
  }
}

function Approvals() {
  const { answer } = useItemActions()
  const review = reviewLook(answer.item.review?.state ?? 'none')
  // The count says it, and who did stands beside it.
  const isCounted =
    answer.item.review?.state === 'approved' && !!answer.approvals?.length
  return (
    <>
      {review && !isCounted ? (
        <span className={cn('inline-flex items-center gap-1', review.tone)}>
          <review.Icon aria-hidden className="size-4" />
          {review.label}
        </span>
      ) : null}
      {answer.approvals?.map(({ name, needed, by }) => {
        const count = needed ? `${by.length} of ${needed}` : `${by.length}`
        return (
          <Hint
            key={name ?? ''}
            label={by.map((person) => person.name).join(', ') || 'Nobody yet'}
            className="text-ink-faint"
          >
            {name ? `${name}: ` : ''}
            {count} {by.length === 1 && !needed ? 'approval' : 'approvals'}
          </Hint>
        )
      })}
    </>
  )
}

/** Who and what it belongs to, each with its picker where that is allowed. */
export function Facts() {
  const { answer } = useItemActions()
  const { item, reviewers, milestone } = answer
  const pull = item.kind === 'pull_request'
  const labels = item.labels ?? []
  const assignees = item.assignees ?? []
  const merge = mergeWords(answer)
  // A row of the list has the milestone among its fields; here it has its own.
  const fields = item.fields?.filter(
    ({ name }) => !milestone || name.toLowerCase() !== 'milestone',
  )
  return (
    <div className="space-y-1.5 px-4 py-4">
      {pull ? (
        <MetaRow icon={<Users />} label="Reviewers">
          {reviewers?.map(({ who, state }) => {
            const verdict = verdictOf({ kind: 'review', name: state })
            return (
              <span key={who.id} className="inline-flex min-w-0 gap-1">
                <PersonLabel person={who} />
                {state ? (
                  <span className={verdict?.tone ?? 'text-ink-faint'}>
                    {(
                      verdict?.label ?? state.replaceAll('_', ' ')
                    ).toLowerCase()}
                  </span>
                ) : null}
              </span>
            )
          })}
          {reviewers?.length ? null : <None />}
          <Approvals />
          <SetPicker
            name="reviewers"
            label="Ask for a review"
            icon={<UserPlus />}
            held={reviewers?.map(({ who }) => who) ?? []}
          />
        </MetaRow>
      ) : null}
      <MetaRow icon={<Tag />} label="Labels">
        {labels.map((label) => (
          <LabelChip key={label.name} label={label} />
        ))}
        {labels.length === 0 ? <None /> : null}
        <SetPicker
          name="labels"
          label="Change labels"
          icon={<Tag />}
          held={labels.map((label) => ({ id: label.name, ...label }))}
        />
      </MetaRow>
      <MetaRow icon={<Users />} label="Assignees">
        {assignees.map((person) => (
          <PersonLabel key={person.id} person={person} />
        ))}
        {assignees.length === 0 ? <None /> : null}
        <SetPicker
          name="assignees"
          label="Change assignees"
          icon={<UserPlus />}
          held={assignees}
        />
      </MetaRow>
      {milestone || answer.can.some(({ action }) => action === 'milestone') ? (
        <MetaRow icon={<Flag />} label="Milestone">
          {milestone ? <span dir="auto">{milestone.title}</span> : <None />}
          <MilestonePicker />
        </MetaRow>
      ) : null}
      {merge ? (
        <MetaRow icon={<GitMerge />} label="Merging">
          <span className="text-ink-faint">{merge}</span>
        </MetaRow>
      ) : null}
      {fields?.map(({ name, value }) => (
        <MetaRow key={name} icon={null} label={name}>
          <span dir="auto">{value}</span>
        </MetaRow>
      ))}
    </div>
  )
}

const RELATIONS: Record<TiedItem['relation'], string> = {
  closes: 'Closes',
  closed_by: 'Closed by',
  blocks: 'Blocks',
  blocked_by: 'Blocked by',
  parent: 'Part of',
  child: 'Has the part',
  relates: 'Related to',
}

export function Ties() {
  const { answer } = useItemActions()
  if (!answer.ties?.length) return null
  return (
    <Section title={`Tied to (${answer.ties.length})`}>
      <ul className="space-y-1">
        {answer.ties.map(({ relation, item }) => (
          <li key={`${relation} ${item.id}`}>
            <a
              href={webUrl(item.url) ?? undefined}
              target="_blank"
              rel="noopener noreferrer"
              className="flex min-w-0 items-center gap-2 rounded-md px-2 py-1.5 text-xs outline-none hover:bg-surface-hover focus-visible:ring-3 focus-visible:ring-ring/50"
            >
              {item.kind && item.state ? (
                <StateGlyph item={{ kind: item.kind, state: item.state }} />
              ) : null}
              <span className="shrink-0 text-ink-faint">
                {RELATIONS[relation]}
              </span>
              <span dir="auto" className="min-w-0 flex-1 truncate">
                {item.title}
              </span>
              <span className="shrink-0 text-ink-faint">{item.label}</span>
            </a>
          </li>
        ))}
      </ul>
    </Section>
  )
}
