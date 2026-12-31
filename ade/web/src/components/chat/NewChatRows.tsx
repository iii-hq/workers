import { X } from '@iii-workers/icons'
import { useRef } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { StatusDot } from '@/components/ui/StatusDot'
import { useClockValue } from '@/hooks/use-clock-value'
import { type NewChatFacts, useNewChatRows } from '@/hooks/use-new-chat-rows'
import { schedulePrompt } from '@/lib/asked-again'
import type { NewChatRow } from '@/lib/new-chat-rows'
import { putRowAway } from '@/lib/put-away'
import { shortAge } from '@/lib/short-age'
import { REVIEW_CHANGES_PROMPT } from './StarterPrompts'

const WORDS = {
  approval: { says: 'Needs your approval', tone: 'warn' },
  question: { says: 'Has a question', tone: 'warn' },
  'run-failed': { says: 'Run failed', tone: 'alert' },
  failed: { says: 'Stopped with an error', tone: 'alert' },
  finished: { says: 'Finished', tone: 'ok' },
  'pull-checks': { says: 'Checks failed', tone: 'alert' },
  'pull-changes': { says: 'Changes were asked for', tone: 'warn' },
  'pull-reply': { says: 'Waits for your answer', tone: 'warn' },
  'pull-review': { says: 'Asks for your review', tone: 'warn' },
  unsent: { says: 'Not sent', tone: 'ghost' },
  'go-on': { says: 'Can go on', tone: 'ok' },
  schedule: { says: 'Make it a schedule?', tone: 'ghost' },
} as const

const MANY = 999

function wordsOf(row: NewChatRow) {
  if (row.kind !== 'changes') return WORDS[row.kind]
  const count = row.count ?? 0
  const files = count > MANY ? `${MANY}+` : count
  return {
    says: count === 1 ? '1 changed file' : `${files} changed files`,
    tone: 'ghost',
  } as const
}

function Age({ at }: { at: number }) {
  return useClockValue((now) => shortAge(at, now))
}

const GROUPS = [
  { group: 'waiting', heading: 'Waiting for you' },
  { group: 'left-off', heading: 'Where you left off' },
  { group: 'suggested', heading: 'Suggestion' },
] as const

interface NewChatRowsProps {
  facts: NewChatFacts
  chatId: string
  /** The chosen project's folder, once it can be read. */
  folder: string | null
  /** Something is typed: the rows step back but keep their place. */
  dormant: boolean
  onOpenChat: (id: string) => void
  /** Puts words in this chat's composer, never sent. */
  onFill: (prompt: string) => void
}

/**
 * Under the box of an empty new chat, for somebody who has used iii: what
 * waits for them, then where they left off. No facts, no rows. Titles are
 * other people's and agents' words, so they are drawn as text and nothing else.
 */
export function NewChatRows({
  facts,
  chatId,
  folder,
  dormant,
  onOpenChat,
  onFill,
}: NewChatRowsProps) {
  const { rows, more } = useNewChatRows(facts, chatId, folder)
  const list = useRef<HTMLElement>(null)
  if (rows.length === 0) return null

  const close = (row: NewChatRow) => {
    // The focus goes to the row that moves up, else to the one before.
    const all = [
      ...(list.current?.querySelectorAll<HTMLElement>('[data-new-chat-row]') ??
        []),
    ]
    const at = rows.indexOf(row)
    const next = all[at + 1] ?? all[at - 1]
    if (next) next.focus()
    else onFill('')
    putRowAway(row)
  }

  return (
    <section
      ref={list}
      aria-label="What waits for you, and what can come next"
      data-dormant={dormant || undefined}
      inert={dormant}
      className="new-chat-rows mt-4 flex flex-col gap-3 font-inter text-sm transition-opacity duration-150 data-dormant:opacity-0"
    >
      {GROUPS.map(({ group, heading }) => {
        const own = rows.filter((row) => row.group === group)
        if (own.length === 0) return null
        return (
          <div key={group} className="flex flex-col gap-1">
            <h2 className="px-3 text-xs text-ink-faint">{heading}</h2>
            <ul className="flex flex-col">
              {own.map((row) => {
                const { says, tone } = wordsOf(row)
                return (
                  <li
                    key={row.key}
                    className="flex min-w-0 items-center rounded-lg pr-1 transition-colors focus-within:bg-surface-hover hover:bg-surface-hover"
                  >
                    <Pressable
                      data-new-chat-row={row.kind}
                      className="flex h-9 min-w-0 flex-1 items-center gap-2.5 rounded-lg px-3 text-left pointer-coarse:h-control-touch"
                      onClick={() => {
                        if (row.chatId) onOpenChat(row.chatId)
                        else if ('url' in row)
                          window.open(row.url, '_blank', 'noopener,noreferrer')
                        else if (row.group === 'suggested' && row.words) {
                          onFill(schedulePrompt(row.words))
                        } else onFill(REVIEW_CHANGES_PROMPT)
                      }}
                    >
                      <StatusDot tone={tone} />
                      <span className="shrink-0 text-ink">{says}</span>
                      <span
                        dir="auto"
                        className="min-w-0 flex-1 truncate text-ink-faint"
                      >
                        {row.title}
                      </span>
                      {'others' in row && row.others ? (
                        <span className="shrink-0 text-xs text-ink-ghost">{`${row.others} more`}</span>
                      ) : null}
                      {'days' in row && row.days ? (
                        <span className="shrink-0 text-xs text-ink-ghost">{`${row.days} days`}</span>
                      ) : null}
                      {row.at > 0 ? (
                        <span className="shrink-0 text-xs text-ink-ghost tabular-nums">
                          <Age at={row.at} />
                        </span>
                      ) : null}
                    </Pressable>
                    <IconButton
                      label={`Put away: ${says}, ${row.title}`}
                      tooltip={false}
                      size="sm"
                      variant="quiet"
                      onClick={() => close(row)}
                    >
                      <X aria-hidden className="size-4" />
                    </IconButton>
                  </li>
                )
              })}
            </ul>
          </div>
        )
      })}
      {more > 0 ? (
        <p className="px-3 text-xs text-ink-ghost">{`${more} more in the chat list`}</p>
      ) : null}
    </section>
  )
}
