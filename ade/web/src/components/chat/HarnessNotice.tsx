/**
 * What a person should know before a message goes to a harness: what it says of
 * itself (`notice`), and that it takes none in a chat on Manual or Auto
 * (`full_only`). The picker shows it under its rows, a chat above its composer.
 */
import { Info, ShieldCheck } from '@iii-workers/icons'
import { useId } from 'react'
import { fullModeMeans } from '@/components/permissions/FullModeConfirmDialog'
import { Button } from '@/components/shadcn/button'
import { Tray } from '@/components/ui/TrayButton'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import type { HarnessEntry, HarnessNotice } from '@/lib/harnesses'
import type { Message } from '@/types/chat'

const fullOnly = (harness: HarnessEntry) => `${harness.name} runs on Full only.`

/**
 * Whether the next message is the first to `harness` in this chat: it has none
 * yet, or another harness wrote its last reply and nothing was sent since.
 */
export function isFirstMessageTo(
  harness: string,
  messages: ReadonlyArray<{ role: Message['role']; agent?: string }>,
): boolean {
  const last = messages.at(-1)
  if (!last) return true
  if (messages.some((message) => message.agent === harness)) return false
  return last.role !== 'user'
}

/** The words, and a link that names where it leads. */
function NoticeText({ notice }: { notice: HarnessNotice }) {
  return (
    <>
      {notice.text}
      {notice.url ? (
        <>
          {' '}
          <a
            href={notice.url.href}
            target="_blank"
            rel="noreferrer"
            className="text-accent-ink hover:underline"
          >
            More at {notice.url.host}
          </a>
        </>
      ) : null}
    </>
  )
}

// viewport: phone chrome — the max-sm utility here is the console's
// phone/desktop line, where the picker's list and effort stand one below the other.
/** Under the picker's rows, for the harnesses those rows belong to. */
export function PickerHarnessNotices({
  harnesses,
}: {
  harnesses: ReadonlyArray<HarnessEntry>
}) {
  const told = harnesses.filter(({ notice, full_only }) => notice || full_only)
  if (told.length === 0) return null
  return (
    <div
      role="note"
      // A phone keeps the room for the models: half a line shows there is more,
      // and the whole notice stands above the composer.
      className="flex max-h-44 shrink-0 flex-col gap-2 overflow-y-auto border-t border-border/70 px-3 py-2 text-xs text-ink-faint max-sm:max-h-20"
    >
      {told.map((harness) => (
        <div
          key={harness.id}
          data-harness-notice={harness.id}
          className="[overflow-wrap:anywhere]"
        >
          {harness.full_only ? <p>{fullOnly(harness)}</p> : null}
          {harness.notice ? (
            <p>
              <NoticeText notice={harness.notice} />
            </p>
          ) : null}
        </div>
      ))}
    </div>
  )
}

/**
 * Above the composer. The press is the person's yes to Full for this chat, so
 * what Full means stands beside it; nothing else switches the chat.
 */
export function ComposerHarnessNotice({
  harness,
  fresh,
  mode,
  disabled,
  onFull,
}: {
  harness: HarnessEntry
  /** The next message is the first to it in this chat. */
  fresh: boolean
  /** The chat's permission mode; null where it has none, or isn't read yet. */
  mode: PermissionMode | null
  /** The mode is fixed for the moment: a turn runs. */
  disabled: boolean
  /** `byKey`: pressed without a pointer, so the focus needs a new place. */
  onFull: (byKey: boolean) => void
}) {
  const meaningId = useId()
  const notice = fresh ? harness.notice : undefined
  const asksForFull =
    harness.full_only === true && mode !== null && mode !== 'full'
  return (
    <>
      {/* Always there, so that a reader hears what comes into it. */}
      <p role="status" className="sr-only">
        {[notice?.text, asksForFull ? fullOnly(harness) : null]
          .filter(Boolean)
          .join(' ')}
      </p>
      {notice || asksForFull ? (
        <Tray
          className="mb-1"
          data-harness-notice={harness.id}
          // Keeps the caret in the composer, whose toolbar a phone folds
          // without it: the button would move away under the finger.
          onPointerDown={(event) => {
            if ((event.target as Element).closest('button'))
              event.preventDefault()
          }}
        >
          <div className="divide-y divide-border text-sm">
            {notice ? (
              <div className="flex max-h-44 items-start gap-2 overflow-y-auto px-3 py-2 text-ink-faint">
                <Info aria-hidden className="mt-0.5 size-4 shrink-0" />
                <p className="min-w-0 flex-1 text-pretty [overflow-wrap:anywhere]">
                  <NoticeText notice={notice} />
                </p>
              </div>
            ) : null}
            {asksForFull ? (
              <div
                data-full-only
                className="flex flex-wrap items-center justify-end gap-x-3 gap-y-2 px-3 py-2"
              >
                <div className="flex min-w-60 flex-1 items-start gap-2">
                  <ShieldCheck
                    aria-hidden
                    className="mt-0.5 size-4 shrink-0 text-ink-faint"
                  />
                  <p
                    id={meaningId}
                    className="min-w-0 flex-1 text-pretty text-ink-faint [overflow-wrap:anywhere]"
                  >
                    <span className="text-ink">{fullOnly(harness)}</span>{' '}
                    {fullModeMeans('this conversation')}
                  </p>
                </div>
                <Button
                  type="button"
                  size="sm"
                  variant="secondary"
                  disabled={disabled}
                  aria-describedby={meaningId}
                  onClick={(event) => onFull(event.detail === 0)}
                >
                  Enable full
                </Button>
              </div>
            ) : null}
          </div>
        </Tray>
      ) : null}
    </>
  )
}
