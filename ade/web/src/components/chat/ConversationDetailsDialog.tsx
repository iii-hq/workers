import type { RefObject } from 'react'
import { useEffect, useId, useRef, useState } from 'react'
import { ProjectIcon } from '@/components/projects/ProjectIcon'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectValue,
} from '@/components/shadcn/select'
import {
  FormDialogContent,
  FormDialogTitle,
  FormSelectTrigger,
} from '@/components/ui/FormDialog'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { useSideChatParent } from '@/hooks/use-side-chat-parent'
import {
  type AutocompactSetting,
  autocompactOf,
  conversationAutocompact,
  fieldTokens,
  formatTokens,
  inheritChoiceLabel,
  sideChatLine,
} from '@/lib/autocompact'
import { getDefaultBackend } from '@/lib/backend'
import {
  CLAUDE_CODE_PROVIDER,
  useClaudeAccounts,
} from '@/lib/backend/claude-accounts'
import { type ChatProject, NO_PROJECT } from '@/lib/backend/projects'
import { isSideChat } from '@/lib/chat-aside'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import type { AccountResolution } from '@/lib/claude-accounts-words'
import {
  chatAccountResolution,
  lockedAccountOf,
} from '@/lib/conversation-account'
import {
  type ConversationDetailsDraft,
  claudeAccountOf,
  detailsDraftOf,
} from '@/lib/conversation-details'
import { effectiveProvider } from '@/lib/conversation-provider'
import { errText } from '@/lib/errors'
import { regenerateTitle } from '@/lib/title-regeneration'
import { cn } from '@/lib/utils'
import type { Conversation } from '@/types/chat'
import { ConversationAccountRow } from './ConversationAccountRow'
import {
  type AutocompactChoice,
  ConversationAutocompactRow,
} from './ConversationAutocompactRow'

/**
 * A section the dialog can open on: the account chip's, and the
 * auto-compact chip's and the settings' overrides table's (phase 3).
 */
export type ConversationDetailsSection = 'account' | 'autocompact'

/** The size "Compact at…" starts at when the conversation had none. */
const AUTOCOMPACT_START = 160_000

/** The size the row's field starts at: its own, else the start size. */
function autocompactSeedOf(setting: AutocompactSetting): number {
  return setting.mode === 'tokens' ? setting.tokens : AUTOCOMPACT_START
}

interface ConversationDetailsDialogProps {
  open: boolean
  conversation: Pick<Conversation, 'title' | 'projectId' | 'sessionMetadata'> &
    Partial<
      Pick<Conversation, 'model' | 'parentId' | 'messages' | 'id' | 'draft'>
    >
  onOpenChange: (open: boolean) => void
  /** Write the draft; a rejection keeps the dialog open with the error. */
  onSave: (draft: ConversationDetailsDraft) => Promise<void> | void
  /** Where focus returns on close (the row that opened it). */
  returnFocusTo?: RefObject<HTMLElement | null>
  /** The engine's projects for the Project select; absent hides the row. */
  projects?: readonly ChatProject[]
  /** Open on this section, its control focused (the account chip). */
  initialSection?: ConversationDetailsSection
  /** A side chat: the account row is text only (its account is locked, D2). */
  sideChat?: boolean
  /**
   * The provider of the conversation's next turn as the chat reads it (the
   * account chip's); read from the conversation when absent.
   */
  provider?: string | null
  /**
   * A side chat's or a sub-agent's account as the chat resolved it (the
   * chip's and the limit card's); null for a conversation that chooses its
   * own. Read from the loaded conversations when absent.
   */
  lockedResolution?: AccountResolution | null
  /** The loaded conversations, where a sub-agent's parent is looked for. */
  conversations?: readonly Conversation[]
}

const FIELD =
  'w-full rounded-lg bg-muted px-3 text-sm text-foreground ring-1 ring-transparent outline-none transition-shadow duration-(--motion-duration-control) selection:bg-primary selection:text-primary-foreground placeholder:text-ink-ghost focus-visible:ring-ring/50'

/**
 * "Conversation details" (chat-projects §1.3.5), in place of the old Rename
 * dialog: the name, the project, the account and auto-compact. F2 and a
 * double-click on the row open it with the name selected; Save writes
 * everything at once.
 */
export function ConversationDetailsDialog({
  open,
  conversation,
  onOpenChange,
  onSave,
  returnFocusTo,
  projects,
  initialSection,
  sideChat = false,
  provider,
  lockedResolution,
  conversations,
}: ConversationDetailsDialogProps) {
  const [draft, setDraft] = useState<ConversationDetailsDraft>(() =>
    detailsDraftOf(conversation),
  )
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const nameRef = useRef<HTMLInputElement>(null)
  const accountRef = useRef<HTMLButtonElement>(null)
  const autocompactRef = useRef<HTMLButtonElement>(null)
  const autocompactFieldRef = useRef<HTMLInputElement>(null)
  const ids = useId()
  // §4.3.5: the account row, for claude-code conversations on an engine
  // with the whole feature (§4.3.6).
  const realBackend = getDefaultBackend().id === 'real'
  const accounts = useClaudeAccounts(realBackend && open)
  const chatProjects = useChatProjects(realBackend && open)
  const showAccount =
    accounts.gate === 'full' &&
    (provider !== undefined ? provider : effectiveProvider(conversation)) ===
      CLAUDE_CODE_PROVIDER
  const locked = lockedAccountOf(conversation, sideChat)
  const projectList = projects ?? chatProjects.projects
  const resolution =
    lockedResolution !== undefined
      ? lockedResolution
      : showAccount && locked
        ? chatAccountResolution({
            conversation,
            sideChat,
            projects: projectList,
            global: accounts.claude?.global ?? null,
            conversations,
          })
        : null
  const openOnAccount = initialSection === 'account' && showAccount
  // §3.3.4: the Auto-compact row, on an engine with phase 3 (D168).
  const caps = useChatCapabilities(realBackend && open)
  // A sub-agent keeps the name its caller gave it, and a chat with no message
  // has nothing to be named after.
  const regenerateId =
    caps.regenerateTitle &&
    !sideChat &&
    !conversation.parentId &&
    !conversation.draft
      ? conversation.id
      : undefined
  const chatSettings = useChatSettings(realBackend && open)
  const showAutocompact = caps.autocompact
  const autocompactLocked = sideChat || isSideChat(conversation)
  // A side chat follows its conversation: read from the engine when it
  // isn't loaded here, never from the side chat's frozen copy (D164).
  const sideChatParent = useSideChatParent({
    conversation,
    conversations,
    enabled: open && showAutocompact && autocompactLocked,
  })
  const [autocompactChoice, setAutocompactChoice] =
    useState<AutocompactChoice>('inherit')
  const [autocompactText, setAutocompactText] = useState('')
  /** The size the field was seeded with, exact: untouched text keeps it. */
  const [autocompactSeed, setAutocompactSeed] = useState(AUTOCOMPACT_START)
  const [autocompactError, setAutocompactError] = useState<string | null>(null)
  /** Everything the person can change, as it was on opening. */
  const openedWith = useRef('')
  const opened = useRef(draft)
  const editable = (
    details: ConversationDetailsDraft,
    choice: AutocompactChoice,
    size: string,
  ) =>
    JSON.stringify([
      details.title,
      details.projectId,
      details.claudeAccount ?? claudeAccountOf(conversation.sessionMetadata),
      choice,
      choice === 'tokens' ? size : null,
    ])
  const openOnAutocompact =
    initialSection === 'autocompact' && showAutocompact && !autocompactLocked
  // What the row inherits is shown only once it is read: the global before
  // the settings answer, and a project before the list does, are unknown.
  const globalRead = chatSettings.loaded
  const projectsRead = chatProjects.loaded || !chatProjects.available
  const inheritedGlobal = globalRead ? chatSettings.autocompact : undefined
  const draftProject =
    projectList.find((project) => project.id === draft.projectId) ??
    (draft.projectId && draft.projectId !== NO_PROJECT && !projectsRead
      ? undefined
      : null)

  // Every open starts from the live values, with the name selected: most
  // edits replace it, so typing straight away is the fast path.
  // biome-ignore lint/correctness/useExhaustiveDependencies: re-seeded per open, not on every live update
  useEffect(() => {
    if (!open) return
    opened.current = detailsDraftOf(conversation)
    setDraft(opened.current)
    setError(null)
    setSaving(false)
    const own = autocompactOf(conversation)
    setAutocompactChoice(own.mode)
    const seed = autocompactSeedOf(own)
    setAutocompactSeed(seed)
    setAutocompactText(formatTokens(seed))
    setAutocompactError(null)
    openedWith.current = editable(opened.current, own.mode, formatTokens(seed))
    const frame = requestAnimationFrame(() => {
      if (openOnAutocompact && autocompactRef.current) {
        autocompactRef.current.focus()
        autocompactRef.current.scrollIntoView?.({ block: 'nearest' })
        return
      }
      if (openOnAccount && accountRef.current) {
        accountRef.current.focus()
        accountRef.current.scrollIntoView?.({ block: 'nearest' })
        return
      }
      nameRef.current?.focus()
      nameRef.current?.select()
    })
    return () => cancelAnimationFrame(frame)
  }, [open])

  const canSave = draft.title.trim().length > 0 && !saving
  /** The row's setting, or null while its size is not a size. */
  const autocompactDraft = (): AutocompactSetting | null => {
    if (autocompactChoice !== 'tokens') return { mode: autocompactChoice }
    // The field shows the size rounded: untouched, it is the exact one, so
    // a save that didn't touch it leaves 123456 alone (the patch drops it).
    const parsed = fieldTokens(autocompactText, autocompactSeed)
    if (!parsed.ok) {
      setAutocompactError(parsed.error)
      autocompactFieldRef.current?.focus()
      return null
    }
    return { mode: 'tokens', tokens: parsed.tokens }
  }

  const submit = async () => {
    if (!canSave) return
    // What the person left alone can have changed elsewhere since: that stays.
    const { title, projectId } = opened.current
    const now = detailsDraftOf(conversation)
    let next = {
      ...draft,
      ...(draft.title === title ? { title: now.title } : {}),
      ...(draft.projectId === projectId ? { projectId: now.projectId } : {}),
    }
    if (showAutocompact && !autocompactLocked) {
      const autocompact = autocompactDraft()
      if (!autocompact) return
      next = { ...next, autocompact }
    }
    setSaving(true)
    setError(null)
    try {
      await onSave(next)
      onOpenChange(false)
    } catch (err) {
      setError(errText(err))
    } finally {
      setSaving(false)
    }
  }

  const projectItems = projects
    ? [
        ...projects.map((project) => ({
          value: project.id,
          label: project.name,
          project,
        })),
        { value: NO_PROJECT, label: 'No project', project: undefined },
      ]
    : []
  const projectValue = projectItems.some(
    (item) => item.value === draft.projectId,
  )
    ? draft.projectId
    : NO_PROJECT

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <FormDialogContent
        className="w-[min(30rem,calc(100vw-2rem))] [--dialog-max-width:30rem]"
        initialFocus={
          openOnAutocompact
            ? autocompactRef
            : openOnAccount
              ? accountRef
              : nameRef
        }
        finalFocus={returnFocusTo}
        // The dialog portals to the body but stays inside the row's React
        // tree, so pointer and key events would bubble to the row.
        onClick={(e) => e.stopPropagation()}
        onDoubleClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => e.stopPropagation()}
      >
        <form
          className="flex max-h-[min(44rem,calc(100dvh-2rem))] flex-col gap-5 overflow-y-auto p-5"
          onSubmit={(e) => {
            e.preventDefault()
            void submit()
          }}
        >
          {/* Clear of the dialog's close button. */}
          <FormDialogTitle className="mr-8">
            Conversation details
          </FormDialogTitle>

          <div className="flex flex-col gap-1.5">
            <div className="flex items-center justify-between gap-3">
              <label
                htmlFor={`${ids}-name`}
                className="text-body font-medium text-foreground"
              >
                Name
              </label>
              {regenerateId ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={() => {
                    const now = editable(
                      draft,
                      autocompactChoice,
                      autocompactText,
                    )
                    if (now !== openedWith.current) {
                      setError('Save or undo your changes first.')
                      return
                    }
                    void regenerateTitle(regenerateId)
                    onOpenChange(false)
                  }}
                >
                  Regenerate title
                </Button>
              ) : null}
            </div>
            <input
              ref={nameRef}
              id={`${ids}-name`}
              name="conversation-title"
              value={draft.title}
              onChange={(e) => {
                const title = e.currentTarget.value
                setDraft((current) => ({ ...current, title }))
              }}
              autoComplete="off"
              spellCheck={false}
              aria-describedby={`${ids}-name-hint`}
              className={cn(FIELD, 'h-10')}
            />
            <p id={`${ids}-name-hint`} className="text-xs text-ink-faint">
              A new conversation gets its name by itself. One you type here
              stays.
            </p>
          </div>

          {projects ? (
            <div className="flex items-center gap-3">
              <label
                htmlFor={`${ids}-project`}
                className="flex-1 text-body font-medium text-foreground"
              >
                Project
              </label>
              <Select
                value={projectValue}
                onValueChange={(value) =>
                  setDraft((current) => ({
                    ...current,
                    projectId: String(value),
                  }))
                }
                items={projectItems}
              >
                <FormSelectTrigger
                  id={`${ids}-project`}
                  aria-label="Project"
                  className="h-9 min-w-44"
                >
                  <SelectValue />
                </FormSelectTrigger>
                <SelectContent align="end">
                  {projectItems.map((item) => (
                    // Typing finds it by its name, not by its icon's letters.
                    <SelectItem
                      key={item.value}
                      value={item.value}
                      label={item.label}
                    >
                      {item.project ? (
                        <ProjectIcon project={item.project} />
                      ) : null}
                      {item.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          ) : null}

          {showAccount ? (
            <ConversationAccountRow
              value={
                draft.claudeAccount ??
                claudeAccountOf(conversation.sessionMetadata)
              }
              onChange={(claudeAccount) =>
                setDraft((current) => ({ ...current, claudeAccount }))
              }
              project={
                projectList.find((project) => project.id === draft.projectId) ??
                null
              }
              data={accounts}
              readOnly={locked !== null}
              resolution={resolution}
              triggerRef={accountRef}
            />
          ) : null}

          {showAutocompact ? (
            <ConversationAutocompactRow
              choice={autocompactChoice}
              text={autocompactText}
              onChoiceChange={(next) => {
                setAutocompactChoice(next)
                setAutocompactError(null)
              }}
              onTextChange={(next) => {
                setAutocompactText(next)
                setAutocompactError(null)
              }}
              inheritLabel={inheritChoiceLabel({
                project: draftProject,
                global: inheritedGlobal,
              })}
              error={autocompactError}
              lockedText={
                autocompactLocked
                  ? sideChatLine(
                      conversationAutocompact({
                        conversation,
                        projects: projectList,
                        global: chatSettings.autocompact,
                        conversations,
                        parent: sideChatParent,
                        globalRead,
                        projectsRead,
                      })?.tokens,
                    )
                  : null
              }
              triggerRef={autocompactRef}
              fieldRef={autocompactFieldRef}
            />
          ) : null}

          {error ? (
            <p role="alert" className="text-sm text-alert">
              {error}
            </p>
          ) : null}

          <div className="flex items-center justify-end gap-2">
            <Button
              size="lg"
              type="button"
              variant="secondary"
              onClick={() => onOpenChange(false)}
            >
              Cancel
            </Button>
            <Button size="lg" type="submit" disabled={!canSave}>
              Save
            </Button>
          </div>
        </form>
      </FormDialogContent>
    </Dialog>
  )
}
