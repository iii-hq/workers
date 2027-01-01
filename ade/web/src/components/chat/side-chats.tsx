import { Dialog as DialogPrimitive } from '@base-ui/react/dialog'
import { formatDateTime } from '@iii-dev/console-ui/format'
import {
  ArrowLeft,
  BookmarkPlus,
  EllipsisVertical,
  MessagesSquare,
  Sparkles,
  Trash2,
} from '@iii-workers/icons'
import {
  type ComponentProps,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from 'react'
import { createPortal } from 'react-dom'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { Sheet, SheetPortal } from '@/components/shadcn/sheet'
import { MenuSheetTitle } from '@/components/sidebar/MenuSheetTitle'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { PhoneHeader } from '@/components/ui/PhoneHeader'
import { useVisualViewportFit } from '@/hooks/use-visual-viewport-fit'
import type { SideChatLock } from '@/lib/chat-aside'
import { usePhoneBack } from '@/lib/phone-shell'
import { PortalScope } from '@/lib/ui-scope'
import { cn } from '@/lib/utils'
import type { ModelOption } from '@/types/chat'
import { CATALOG_MODEL_KEY_SEP } from '@/types/chat'
import { formatModelLabel, modelFamily } from './model-picker-presentation'
import { effortStopLabel } from './ReasoningEffortSlider'

/**
 * The engine side chat's pieces (chat-projects §2.3.2): the pane header, the
 * fork strip, the "⋯" menu, the phone page and the "Bring back" toast.
 * `ChatAside` puts them together around a `ChatView` in side mode.
 */

function clockTime(at: number): string {
  return formatDateTime(at, {
    date: false,
    time: { hour: '2-digit', minute: '2-digit' },
  })
}

/** How a side chat's lock reads: "Claude Opus 5.5 · High" (wide) and
 *  "Opus 5.5 · High" (phone), plus the catalog key to send with. */
export interface LockPresentation {
  label: string
  short: string
  /** The meta line above the composer: the label, then the account. */
  meta: string
  /** A catalog key for the composer's send gate; the send names none. */
  model?: string
}

export function lockPresentation(
  lock: SideChatLock | null,
  fallback: { model: string | null; thinkingLevel?: string | null },
  options: readonly ModelOption[],
): LockPresentation {
  const raw = lock?.model ?? fallback.model ?? ''
  const provider =
    lock?.provider ??
    (raw.includes(CATALOG_MODEL_KEY_SEP)
      ? raw.slice(0, raw.indexOf(CATALOG_MODEL_KEY_SEP))
      : undefined)
  const bare = raw.includes(CATALOG_MODEL_KEY_SEP)
    ? raw.slice(
        raw.indexOf(CATALOG_MODEL_KEY_SEP) + CATALOG_MODEL_KEY_SEP.length,
      )
    : raw
  const key = provider ? `${provider}${CATALOG_MODEL_KEY_SEP}${bare}` : bare
  const option =
    options.find((o) => o.id === key) ??
    options.find(
      (o) => o.id === bare || o.id.endsWith(`${CATALOG_MODEL_KEY_SEP}${bare}`),
    )
  // Phone: the composer's short form ("Opus 5.5"); wide: the family named
  // in front of it ("Claude Opus 5.5").
  const shortName = formatModelLabel(option?.label ?? (bare || 'Model'))
  const name =
    modelFamily(option?.id ?? key, option?.label ?? bare) === 'claude' &&
    !/^claude\b/i.test(shortName)
      ? `Claude ${shortName}`
      : shortName
  // Always named (D97). A lock without `thinking_level` ran at the model's
  // default effort, which the composer's model menu and effort slider call
  // "Default" (`effortStopLabel`); the same word is used here.
  const level = lock ? lock.thinkingLevel : fallback.thinkingLevel
  const effort = effortStopLabel(level ? level : 'default')
  const label = `${name} · ${effort}`
  const short = `${shortName} · ${effort}`
  const meta = lock?.account ? `${label} · ${lock.account}` : label
  return { label, short, meta, ...(key ? { model: option?.id ?? key } : {}) }
}

/** The fork strip's words: where it was forked, and that it reuses the cache. */
export function forkStripText({
  at,
  fromUser,
  parentTitle,
  compact,
}: {
  at: number
  fromUser: boolean
  parentTitle: string
  compact: boolean
}): string {
  const point = fromUser ? 'your message' : "the agent's reply"
  // The time never breaks across lines ("03:50 / AM"), and the dot after
  // it never starts one.
  const time = clockTime(at).replace(/\s/g, '\u00a0')
  return compact
    ? `Forked from ${point} at ${time}\u00a0· same model and effort, cached`
    : `Knows the conversation up to ${point} at ${clockTime(at)} and runs on its model and effort, so it reuses its cache. Nothing here goes into ${parentTitle}.`
}

/**
 * Where the side chat was forked. In a pane it is a line of text; on a phone
 * (`compact`) the page header already names the chat it came from, so it
 * is a quiet centred line at the top of the transcript, like a timestamp.
 */
export function SideChatForkStrip({
  text,
  compact = false,
}: {
  text: string
  compact?: boolean
}) {
  return (
    <p
      data-side-chat-strip=""
      className={cn(
        'shrink-0 font-inter text-body text-ink-faint',
        compact
          ? 'px-6 pt-3 pb-1 text-center text-balance'
          : 'px-4 pt-3 pb-1 text-pretty',
      )}
    >
      {text}
    </p>
  )
}

/** The "⋯" menu: Summarize, Keep, Delete… (the last confirms). */
export function SideChatMenu({
  label = 'Side chat menu',
  title,
  parentTitle,
  busy,
  onSummarize,
  onKeep,
  onDelete,
  size = 'icon-sm',
}: {
  label?: string
  /** The side chat and where it came from, for a phone's sheet. */
  title: string
  parentTitle: string
  busy?: boolean
  onSummarize: () => void
  onKeep: () => void
  onDelete: () => void
  /** The trigger's square: `icon-touch` in a phone page's header. */
  size?: Extract<ComponentProps<typeof Button>['size'], `icon${string}`>
}) {
  const [confirm, setConfirm] = useState(false)
  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger
          aria-label={label}
          data-side-chat-menu=""
          render={<Button variant="quiet" size={size} />}
        >
          <EllipsisVertical
            aria-hidden
            className={size === 'icon-touch' ? 'size-5' : 'size-4'}
          />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="min-w-56">
          <MenuSheetTitle title={title} description={`From ${parentTitle}`} />
          <DropdownMenuItem disabled={busy} onClick={onSummarize}>
            <Sparkles aria-hidden />
            Summarize for the main chat
          </DropdownMenuItem>
          <DropdownMenuItem disabled={busy} onClick={onKeep}>
            <BookmarkPlus aria-hidden />
            Keep as a conversation
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            variant="destructive"
            onClick={() => setConfirm(true)}
          >
            <Trash2 aria-hidden />
            Delete…
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <ConfirmSideChatDelete
        open={confirm}
        onOpenChange={setConfirm}
        onConfirm={onDelete}
      />
    </>
  )
}

/** "Delete this side chat?" with "Cancel" and "Delete" (§2.3.2). */
export function ConfirmSideChatDelete({
  open,
  onOpenChange,
  onConfirm,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  onConfirm: () => void
}) {
  return (
    <ConfirmDialog
      open={open}
      onOpenChange={onOpenChange}
      title="Delete this side chat?"
      confirmLabel="Delete"
      cancelLabel="Cancel"
      tone="danger"
      onConfirm={() => {
        onOpenChange(false)
        onConfirm()
      }}
    />
  )
}

/** The pane's header while a side chat is open: back to Context, the title, ⋯. */
export function SideChatHeader({
  title,
  onBack,
  menu,
}: {
  title: string
  onBack: () => void
  menu: ReactNode
}) {
  return (
    <div
      className="flex min-w-0 flex-1 items-center gap-1 self-stretch font-inter"
      data-side-chat-header=""
    >
      <Button
        type="button"
        variant="quiet"
        onClick={onBack}
        aria-label="Back to context"
      >
        <ArrowLeft aria-hidden className="size-4" />
        Context
      </Button>
      <MessagesSquare
        aria-hidden
        className="ml-1 size-4 shrink-0 text-ink-faint"
      />
      <h2
        className="min-w-0 flex-1 truncate text-sm font-semibold text-ink"
        title={title}
      >
        {title}
      </h2>
      {menu}
    </div>
  )
}

/** A phone page over the conversation, in from the right: the whole screen, or
 *  its right side where the list stands beside the conversation. */
export const PHONE_PAGE =
  'side-panel-safe-area fixed inset-0 z-50 flex h-dvh w-screen flex-col bg-background font-sans text-ink transition-transform duration-(--motion-duration-panel) ease-(--motion-ease-enter) focus:outline-none data-ending-style:translate-x-full data-starting-style:translate-x-full motion-reduce:transition-none split:left-auto split:w-104 split:border-l split:border-edge'

/** Dims what such a page leaves in sight; a tap on it closes the page. */
export function PhonePageScrim() {
  return (
    <DialogPrimitive.Backdrop className="iii-ui-motion-sheet-overlay fixed inset-0 z-50 hidden bg-scrim split:block" />
  )
}

interface SideChatPageProps {
  onBack: () => void
  /** Where Back goes: the Context page or the conversation. */
  backLabel: string
  parentTitle: string
  title: string
  menu: ReactNode
  children: ReactNode
}

/**
 * A side chat on a phone: a page over the conversation or over its Context
 * page, with the title, "From <conversation>", a way back and the menu. It
 * follows the visual viewport, so a raised keyboard shrinks it.
 */
export function SideChatPage({
  open,
  ...page
}: SideChatPageProps & { open: boolean }) {
  usePhoneBack(open, page.onBack)
  // The chat is let go the moment Back is pressed; the page keeps its name
  // until it has slid out.
  const shown = useRef(page)
  if (open) shown.current = page
  return (
    <Sheet
      open={open}
      onOpenChange={(next) => {
        if (!next) page.onBack()
      }}
    >
      <SheetPortal>
        <PortalScope>
          <PhonePageScrim />
          <SideChatPageContent
            {...page}
            title={shown.current.title}
            backLabel={shown.current.backLabel}
          />
        </PortalScope>
      </SheetPortal>
    </Sheet>
  )
}

function SideChatPageContent({
  onBack,
  backLabel,
  parentTitle,
  title,
  menu,
  children,
}: SideChatPageProps) {
  const ref = useRef<HTMLDivElement>(null)
  useVisualViewportFit(ref)
  return (
    <DialogPrimitive.Popup
      ref={ref}
      aria-describedby={undefined}
      aria-label={`Sidechat of ${parentTitle}`}
      data-side-chat-page=""
      className={PHONE_PAGE}
    >
      <PhoneHeader
        onBack={onBack}
        backLabel={backLabel}
        title={<span className="truncate">{title}</span>}
        subtitle={<span className="truncate">From {parentTitle}</span>}
        actions={menu}
      />
      <div className="flex min-h-0 flex-1 flex-col">{children}</div>
    </DialogPrimitive.Popup>
  )
}

const TOAST_MS = 5000

/** "Added to the <conversation> composer", with "Open" on a phone. */
export function SideChatToast({
  toast,
  onDismiss,
}: {
  toast: {
    seq: number
    text: string
    action?: { label: string; run: () => void }
  } | null
  onDismiss: () => void
}) {
  const dismissRef = useRef(onDismiss)
  dismissRef.current = onDismiss
  const seq = toast?.seq
  useEffect(() => {
    if (seq === undefined) return
    const timer = window.setTimeout(() => dismissRef.current(), TOAST_MS)
    return () => window.clearTimeout(timer)
  }, [seq])
  if (!toast || typeof document === 'undefined') return null
  return createPortal(
    <PortalScope>
      <div
        role="status"
        data-side-chat-toast=""
        className={cn(
          'fixed z-60 flex items-center gap-2 rounded-xl bg-popover py-1.5 pr-1.5 pl-3.5 font-inter text-sm text-ink shadow-floating ring-1 ring-popover-edge',
          // With an action it is a phone's: a card over the composer.
          toast.action
            ? 'inset-x-4 bottom-[calc(env(safe-area-inset-bottom)+7.5rem)]'
            : 'bottom-22 left-1/2 min-h-11 max-w-[calc(100vw-2rem)] -translate-x-1/2 pr-3.5',
        )}
      >
        <span className="min-w-0 flex-1 text-pretty">{toast.text}</span>
        {toast.action ? (
          <Button
            type="button"
            variant="ghost"
            size="touch"
            onClick={() => {
              toast.action?.run()
              onDismiss()
            }}
          >
            {toast.action.label}
          </Button>
        ) : null}
      </div>
    </PortalScope>,
    document.body,
  )
}
