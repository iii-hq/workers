import type { ReactNode, RefObject } from 'react'
import { useEffect, useId, useRef, useState } from 'react'
import {
  FullModeConfirmContent,
  FullModeConfirmDialog,
} from '@/components/permissions/FullModeConfirmDialog'
import { PermissionModePickerPanel } from '@/components/permissions/PermissionModePicker'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectValue,
} from '@/components/shadcn/select'
import { Switch } from '@/components/shadcn/switch'
import { FormSelectTrigger } from '@/components/ui/FormDialog'
import { Pressable } from '@/components/ui/Pressable'
import {
  SheetMenuGroup,
  SheetMenuRow,
  SheetOptionList,
  useSheetNavigation,
} from '@/components/ui/SheetNavigation'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { useSideChatParent } from '@/hooks/use-side-chat-parent'
import {
  type AutocompactSetting,
  autocompactOf,
  conversationAutocompact,
  fieldTokens,
  formatTokens,
  inheritChoiceLabel,
  ONLY_MODEL_LIMIT,
  SECTION_LABEL,
  sideChatLine,
  VALUE_LEAD,
} from '@/lib/autocompact'
import { getDefaultBackend } from '@/lib/backend'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import {
  CLAUDE_CODE_PROVIDER,
  useClaudeAccounts,
} from '@/lib/backend/claude-accounts'
import { type ChatProject, NO_PROJECT } from '@/lib/backend/projects'
import { isSideChat } from '@/lib/chat-aside'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import {
  ACCOUNT_ROW_LABEL,
  type AccountResolution,
} from '@/lib/claude-accounts-words'
import {
  chatAccountResolution,
  lockedAccountOf,
} from '@/lib/conversation-account'
import {
  type ConversationDetailsDraft,
  claudeAccountOf,
  DESCRIPTION_COUNTER_FROM,
  DESCRIPTION_MAX,
  descriptionHistory,
  detailsDraftOf,
} from '@/lib/conversation-details'
import { effectiveProvider } from '@/lib/conversation-provider'
import { errText } from '@/lib/errors'
import { shortAge } from '@/lib/short-age'
import { cn } from '@/lib/utils'
import type { Conversation } from '@/types/chat'
import { ByAgentPill } from './ByAgentPill'
import {
  ChatSheetActions,
  ChatSheetBody,
  ChatSheetContent,
  ChatSheetHeader,
  SheetError,
  useActionSize,
} from './ChatSheet'
import {
  accountChoiceLabel,
  ConversationAccountPage,
  ConversationAccountRow,
} from './ConversationAccountRow'
import {
  type AutocompactChoice,
  ConversationAutocompactPage,
  ConversationAutocompactRow,
} from './ConversationAutocompactRow'

/**
 * A section the dialog can open on: the account chip's, and the
 * auto-compact chip's and the settings' overrides table's (phase 3).
 */
export type ConversationDetailsSection = 'account' | 'autocompact'

/** The phone's pages: the conversation, then one page per row. */
type DetailsPage =
  | 'root'
  | 'description'
  | 'project'
  | 'account'
  | 'autocompact'
  | 'permissions'
  | 'full'

const PERMISSION_MODES: { value: PermissionMode; label: string }[] = [
  { value: 'manual', label: 'Manual' },
  { value: 'auto', label: 'Auto' },
  { value: 'full', label: 'Full' },
]

/** The size "Compact at…" starts at when the conversation had none. */
const AUTOCOMPACT_START = 160_000

/** The size the row's field starts at: its own, else the start size. */
function autocompactSeedOf(setting: AutocompactSetting): number {
  return setting.mode === 'tokens' ? setting.tokens : AUTOCOMPACT_START
}

interface ConversationDetailsDialogProps {
  open: boolean
  conversation: Pick<
    Conversation,
    | 'title'
    | 'description'
    | 'descriptionBy'
    | 'descriptionAtMs'
    | 'projectId'
    | 'sessionMetadata'
  > &
    Partial<Pick<Conversation, 'model' | 'parentId' | 'messages' | 'id'>>
  onOpenChange: (open: boolean) => void
  /** Write the draft; a rejection keeps the dialog open with the error. */
  onSave: (draft: ConversationDetailsDraft) => Promise<void> | void
  /** Where focus returns on close (the row that opened it). */
  returnFocusTo?: RefObject<HTMLElement | null>
  /** The engine's projects for the Project select; absent hides the row. */
  projects?: readonly ChatProject[]
  /**
   * Show "Let the agent keep it up to date": the engine has
   * `harness::set-description` and Session descriptions is on.
   */
  agentSwitch?: boolean
  /** Clock for the relative times (tests). */
  now?: number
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
  /**
   * This chat's approval mode, where the caller has read it; absent hides
   * the row. Written on Save, with the rest.
   */
  permissions?: {
    mode: PermissionMode
    onChange: (next: PermissionMode) => Promise<unknown>
  }
}

const FIELD =
  'w-full rounded-lg border border-input bg-field px-3 text-foreground ring-1 ring-transparent outline-none transition-shadow duration-(--motion-duration-control) selection:bg-primary selection:text-primary-foreground placeholder:text-ink-ghost focus-visible:ring-ring/50'

/** A row of the sheet's first page; the page's way back returns to it. */
function PageRow({
  page,
  label,
  value,
  onOpen,
}: {
  page: DetailsPage
  label: string
  value: ReactNode
  onOpen: (page: DetailsPage) => void
}) {
  return (
    <div data-details-row={page}>
      <SheetMenuRow label={label} value={value} onClick={() => onOpen(page)} />
    </div>
  )
}

/**
 * "Conversation details" (chat-projects §1.3.5), in place of the old Rename
 * dialog: the name, the one-line description with who wrote it, the agent's
 * switch, the recent descriptions and the project. F2 and a double-click on
 * the row open it with the name selected; Save writes everything at once.
 * On a phone it is a sheet: the name, then a row per detail that opens its
 * own page, with Cancel and Save under every one.
 */
export function ConversationDetailsDialog({
  open,
  conversation,
  onOpenChange,
  onSave,
  returnFocusTo,
  projects,
  agentSwitch = false,
  now,
  initialSection,
  sideChat = false,
  provider,
  lockedResolution,
  conversations,
  permissions,
}: ConversationDetailsDialogProps) {
  const narrow = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const actionSize = useActionSize()
  const { page, push, back, reset } = useSheetNavigation<DetailsPage>('root')
  const formRef = useRef<HTMLFormElement>(null)
  /** The mode chosen here; null leaves the chat's own. */
  const [modeDraft, setModeDraft] = useState<PermissionMode | null>(null)
  const [askFull, setAskFull] = useState(false)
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
  const openOnAutocompact =
    initialSection === 'autocompact' && showAutocompact && !autocompactLocked
  const history = descriptionHistory(conversation.sessionMetadata)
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
    setDraft(detailsDraftOf(conversation))
    setError(null)
    setSaving(false)
    const own = autocompactOf(conversation)
    setAutocompactChoice(own.mode)
    const seed = autocompactSeedOf(own)
    setAutocompactSeed(seed)
    setAutocompactText(formatTokens(seed))
    setAutocompactError(null)
    setModeDraft(null)
    setAskFull(false)
    reset()
    if (narrow) {
      // The chip's page, or the first one. No field takes the focus: that
      // would raise the keyboard over the sheet.
      if (openOnAutocompact) push('autocompact')
      else if (openOnAccount) push('account')
      return
    }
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
  const byAgent =
    conversation.descriptionBy === 'agent' &&
    draft.description === (conversation.description ?? '')

  const editDescription = (text: string) =>
    setDraft((current) => ({
      ...current,
      // One line: a pasted newline becomes a space.
      description: text.replace(/[\r\n]+/g, ' ').slice(0, DESCRIPTION_MAX),
      // Editing it yourself turns the agent's switch off.
      agentKeepsIt: false,
    }))

  /** The row's setting, or null while its size is not a size. */
  const autocompactDraft = (): AutocompactSetting | null => {
    if (autocompactChoice !== 'tokens') return { mode: autocompactChoice }
    // The field shows the size rounded: untouched, it is the exact one, so
    // a save that didn't touch it leaves 123456 alone (the patch drops it).
    const parsed = fieldTokens(autocompactText, autocompactSeed)
    if (!parsed.ok) {
      setAutocompactError(parsed.error)
      if (narrow) push('autocompact')
      autocompactFieldRef.current?.focus()
      return null
    }
    return { mode: 'tokens', tokens: parsed.tokens }
  }

  const submit = async () => {
    if (!canSave) return
    let next = draft
    if (showAutocompact && !autocompactLocked) {
      const autocompact = autocompactDraft()
      if (!autocompact) return
      next = { ...draft, autocompact }
    }
    setSaving(true)
    setError(null)
    try {
      await onSave(next)
      if (permissions && modeDraft && modeDraft !== permissions.mode)
        await permissions.onChange(modeDraft)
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
          color: project.color,
        })),
        { value: NO_PROJECT, label: 'No project', color: undefined },
      ]
    : []
  const projectValue = projectItems.some(
    (item) => item.value === draft.projectId,
  )
    ? draft.projectId
    : NO_PROJECT

  const mode = modeDraft ?? permissions?.mode
  const accountInput = {
    value: draft.claudeAccount ?? claudeAccountOf(conversation.sessionMetadata),
    project:
      projectList.find((project) => project.id === draft.projectId) ?? null,
    data: accounts,
    resolution,
  }
  const setAccount = (claudeAccount: string) =>
    setDraft((current) => ({ ...current, claudeAccount }))
  const setProject = (projectId: string) =>
    setDraft((current) => ({ ...current, projectId }))
  const autocompactProps = {
    choice: autocompactChoice,
    text: autocompactText,
    onChoiceChange: (next: AutocompactChoice) => {
      setAutocompactChoice(next)
      setAutocompactError(null)
    },
    onTextChange: (next: string) => {
      setAutocompactText(next)
      setAutocompactError(null)
    },
    inheritLabel: inheritChoiceLabel({
      project: draftProject,
      global: inheritedGlobal,
    }),
    error: autocompactError,
    lockedText: autocompactLocked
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
      : null,
    fieldRef: autocompactFieldRef,
  }

  const nameField = (
    <div className="flex flex-col gap-1.5">
      <label
        htmlFor={`${ids}-name`}
        className="text-body font-medium text-foreground"
      >
        Name
      </label>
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
        enterKeyHint="done"
        aria-describedby={`${ids}-name-hint`}
        className={cn(FIELD, narrow ? 'h-12 text-base' : 'h-10 text-sm')}
      />
      <p id={`${ids}-name-hint`} className="text-body text-ink-faint">
        Yours. The agent names a new conversation once, from its first message;
        it never renames one you named.
      </p>
    </div>
  )

  const descriptionField = (
    <div className="flex flex-col gap-1.5">
      <div className="flex min-h-5 items-center gap-2">
        <label
          htmlFor={`${ids}-description`}
          className={
            // The page's title says it on a phone.
            narrow ? 'sr-only' : 'text-body font-medium text-foreground'
          }
        >
          Description
        </label>
        {byAgent ? (
          <ByAgentPill atMs={conversation.descriptionAtMs} now={now} />
        ) : null}
        {draft.description.length >= DESCRIPTION_COUNTER_FROM ? (
          <span
            className="ml-auto font-mono text-xs text-ink-faint tabular-nums"
            aria-live="polite"
          >
            {draft.description.length}/{DESCRIPTION_MAX}
          </span>
        ) : null}
      </div>
      <textarea
        id={`${ids}-description`}
        name="conversation-description"
        rows={narrow ? 3 : 2}
        value={draft.description}
        maxLength={DESCRIPTION_MAX}
        onChange={(e) => editDescription(e.currentTarget.value)}
        onKeyDown={(e) => {
          // One line of value: Enter saves, as in the name field.
          if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault()
            void submit()
          }
        }}
        className={cn(
          FIELD,
          'resize-none py-2',
          narrow ? 'text-base' : 'text-sm leading-5',
        )}
      />
    </div>
  )

  const agentField = agentSwitch ? (
    <div className="flex items-start gap-3">
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <label
          htmlFor={`${ids}-agent`}
          className={
            narrow
              ? 'text-base leading-5.5 text-foreground'
              : 'text-body font-medium text-foreground'
          }
        >
          Let the agent keep it up to date
        </label>
        <p id={`${ids}-agent-hint`} className="text-body text-ink-faint">
          It updates the description inside the turn it is already running,
          never with a turn of its own. Editing it yourself turns this off.
        </p>
      </div>
      <Switch
        id={`${ids}-agent`}
        aria-describedby={`${ids}-agent-hint`}
        checked={draft.agentKeepsIt}
        onCheckedChange={(checked) =>
          setDraft((current) => ({
            ...current,
            agentKeepsIt: checked === true,
          }))
        }
      />
    </div>
  ) : null

  const historyField =
    history.length > 0 ? (
      <div className="flex flex-col gap-1">
        <span
          id={`${ids}-history`}
          className="text-body font-medium text-foreground"
        >
          Recent descriptions
        </span>
        <ul aria-labelledby={`${ids}-history`} className="flex flex-col">
          {history.map((entry) => (
            <li key={`${entry.at_ms}:${entry.text}`}>
              <Pressable
                onClick={() => editDescription(entry.text)}
                className="flex min-h-control-lg w-full items-center gap-2 rounded-md px-2 text-left text-sm hover:bg-surface-hover pointer-coarse:min-h-control-touch"
              >
                <span className="w-11 shrink-0 font-mono text-xs text-ink-faint">
                  {entry.by === 'agent' ? 'agent' : 'you'}
                </span>
                <span className="min-w-0 flex-1 truncate text-ink">
                  {entry.text}
                </span>
                <span className="shrink-0 font-mono text-xs text-ink-faint tabular-nums">
                  {entry.at_ms ? shortAge(entry.at_ms, now) : ''}
                </span>
              </Pressable>
            </li>
          ))}
        </ul>
      </div>
    ) : null

  const goBack = () => {
    const from = page === 'full' ? 'permissions' : page
    back()
    requestAnimationFrame(() =>
      formRef.current
        ?.querySelector<HTMLElement>(`[data-details-row="${from}"] button`)
        ?.focus({ preventScroll: true }),
    )
  }

  const pages: Record<DetailsPage, { title: string; body: ReactNode }> = {
    root: {
      title: 'Conversation details',
      body: (
        <>
          {nameField}
          <SheetMenuGroup>
            <PageRow
              page="description"
              label="Description"
              value={draft.description || 'None'}
              onOpen={push}
            />
            {projects ? (
              <PageRow
                page="project"
                label="Project"
                value={
                  projectItems.find((item) => item.value === projectValue)
                    ?.label
                }
                onOpen={push}
              />
            ) : null}
            {showAccount ? (
              <PageRow
                page="account"
                label="Account"
                value={
                  locked !== null && resolution?.account
                    ? accounts.nameOf(resolution.account)
                    : accountChoiceLabel(accountInput)
                }
                onOpen={push}
              />
            ) : null}
            {showAutocompact ? (
              <PageRow
                page="autocompact"
                label={SECTION_LABEL}
                value={
                  autocompactLocked
                    ? 'As its conversation'
                    : autocompactChoice === 'inherit'
                      ? autocompactProps.inheritLabel
                      : autocompactChoice === 'off'
                        ? ONLY_MODEL_LIMIT
                        : `${VALUE_LEAD} ${autocompactText}`
                }
                onOpen={push}
              />
            ) : null}
            {permissions ? (
              <PageRow
                page="permissions"
                label="Permissions"
                value={
                  PERMISSION_MODES.find((item) => item.value === mode)?.label
                }
                onOpen={push}
              />
            ) : null}
          </SheetMenuGroup>
        </>
      ),
    },
    description: {
      title: 'Description',
      body: (
        <>
          {descriptionField}
          {agentField}
          {historyField}
        </>
      ),
    },
    project: {
      title: 'Project',
      body: (
        <SheetOptionList
          value={projectValue}
          onChange={setProject}
          options={projectItems.map((item) => ({
            value: item.value,
            label: item.label,
            icon: <FolderGlyph color={item.color} />,
          }))}
        />
      ),
    },
    account: {
      title: ACCOUNT_ROW_LABEL,
      body: (
        <ConversationAccountPage
          {...accountInput}
          onChange={setAccount}
          readOnly={locked !== null}
        />
      ),
    },
    autocompact: {
      title: SECTION_LABEL,
      body: <ConversationAutocompactPage {...autocompactProps} />,
    },
    permissions: {
      title: 'Permissions',
      body: (
        <PermissionModePickerPanel
          value={mode ?? 'manual'}
          onChange={setModeDraft}
          onRequestFull={() => push('full')}
        />
      ),
    },
    full: {
      title: 'Enable full permissions',
      body: (
        <FullModeConfirmContent
          onCancel={goBack}
          onConfirm={() => {
            setModeDraft('full')
            goBack()
          }}
        />
      ),
    },
  }

  const wideBody = (
    <>
      {nameField}
      {descriptionField}
      {agentField}
      {historyField}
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
            onValueChange={(value) => setProject(String(value))}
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
                <SelectItem key={item.value} value={item.value}>
                  {item.color ? <FolderGlyph color={item.color} /> : null}
                  {item.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      ) : null}
      {showAccount ? (
        <ConversationAccountRow
          {...accountInput}
          onChange={setAccount}
          readOnly={locked !== null}
          triggerRef={accountRef}
        />
      ) : null}
      {showAutocompact ? (
        <ConversationAutocompactRow
          {...autocompactProps}
          triggerRef={autocompactRef}
        />
      ) : null}
      {permissions ? (
        <div className="flex items-center gap-3">
          <span
            id={`${ids}-permissions`}
            className="flex-1 text-body font-medium text-foreground"
          >
            Permissions
          </span>
          <Select
            value={mode}
            onValueChange={(value) => {
              if (value === 'full' && mode !== 'full') setAskFull(true)
              else setModeDraft(value as PermissionMode)
            }}
            items={PERMISSION_MODES}
          >
            <FormSelectTrigger
              aria-labelledby={`${ids}-permissions`}
              className="h-9 min-w-44"
            >
              <SelectValue />
            </FormSelectTrigger>
            <SelectContent align="end">
              {PERMISSION_MODES.map((item) => (
                <SelectItem key={item.value} value={item.value}>
                  {item.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <FullModeConfirmDialog
            open={askFull}
            onOpenChange={setAskFull}
            onConfirm={() => setModeDraft('full')}
            scope="conversation"
          />
        </div>
      ) : null}
    </>
  )

  const shown = pages[page]
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <ChatSheetContent
        // On a phone the sheet itself: a field would raise the keyboard.
        initialFocus={
          narrow
            ? undefined
            : openOnAutocompact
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
          ref={formRef}
          className="flex min-h-0 flex-1 flex-col"
          onSubmit={(e) => {
            e.preventDefault()
            void submit()
          }}
        >
          {narrow ? (
            <ChatSheetHeader
              key={page}
              title={shown.title}
              subtitle={
                page === 'root' ? (
                  <span className="block truncate">{conversation.title}</span>
                ) : undefined
              }
              onBack={page === 'root' ? undefined : goBack}
            />
          ) : (
            <ChatSheetHeader title="Conversation details" />
          )}
          <ChatSheetBody className="flex-1 gap-5 pb-4">
            {narrow ? shown.body : wideBody}
            {error ? <SheetError>{error}</SheetError> : null}
          </ChatSheetBody>
          {/* Full's own question has its own two answers. */}
          {narrow && page === 'full' ? null : (
            <ChatSheetActions ruled>
              <Button
                size={actionSize}
                type="button"
                variant="secondary"
                onClick={() => onOpenChange(false)}
              >
                Cancel
              </Button>
              <Button size={actionSize} type="submit" disabled={!canSave}>
                Save
              </Button>
            </ChatSheetActions>
          )}
        </form>
      </ChatSheetContent>
    </Dialog>
  )
}
