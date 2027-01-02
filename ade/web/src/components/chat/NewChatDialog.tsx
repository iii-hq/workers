import { CornerDownLeft, Maximize2 } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogContent, DialogTitle } from '@/components/shadcn/dialog'
import { IconButton } from '@/components/ui/IconButton'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { useNewChatStart } from '@/hooks/use-new-chat-start'
import { attachmentsFromFiles } from '@/lib/attachments/from-files'
import { withOwnNames } from '@/lib/attachments/names'
import { getDefaultBackend } from '@/lib/backend'
import { recentFolderPaths } from '@/lib/backend/folders'
import { NO_PROJECT } from '@/lib/backend/projects'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { takesProfiles, useHarnessCatalog } from '@/lib/harnesses'
import { formatBinding } from '@/lib/keybindings/bindings'
import {
  atEffort,
  type ModelSelection,
  type NewChatStart,
} from '@/lib/new-chats'
import { isSendEvent, sendBinding, useSendKey } from '@/lib/send-key'
import {
  loadLastModel,
  loadLastThinkingLevel,
  loadNewChatNoProject,
} from '@/lib/storage'
import { useExtComposerActions } from '@/lib/ui-slots'
import { VOICE_ACTION_ID } from '@/lib/voice-setup'
import {
  type AgentProfileChangeOptions,
  type AgentProfileSnapshot,
  type Attachment,
  DEFAULT_THINKING_LEVEL,
  type ModelId,
  type ModelOption,
  type ThinkingLevel,
} from '@/types/chat'
import { AgentProfilePicker } from './AgentProfilePicker'
import { AttachmentButton } from './AttachmentButton'
import { AttachmentChip } from './AttachmentChip'
import { DefaultModelPicker, useSelectionNote } from './DefaultModelPicker'
import { DirectoryPicker } from './DirectoryPicker'
import { ModelPicker } from './ModelPicker'
import {
  DEFAULT_SYSTEM_PROMPT_STATE,
  type SystemPromptState,
} from './system-prompt-selection'
import { VoiceSetupMic } from './VoiceSetupMic'

export interface NewChatDraft {
  text: string
  /** The harness it runs in; absent, the one a new chat starts in. */
  harness?: string
  model: ModelId | null
  thinkingLevel: ThinkingLevel
  /**
   * On a harness with a model for new chats: that one, or the one picked in its
   * place. It counts instead of the two above.
   */
  start?: { from: NewChatStart; picked: boolean }
  workingDir: string | null
  /** The chat's name, when it is not to come from its first message. */
  title?: string
  /** "No project" was picked: the chat starts without a folder, and the
      last-used one is not filled in behind it. */
  noProject?: boolean
  /** The Directory agent profile to freeze onto the chat, if one is chosen. */
  agentProfile?: AgentProfileSnapshot
  systemPrompt: SystemPromptState
  /** Files attached in the dialog; they go out with the first message. */
  attachments: Attachment[]
}

interface NewChatDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  modelOptions: ModelOption[]
  catalogLoading: boolean
  /** The user pressed Create: start the chat and send this first message. */
  onCreate: (draft: NewChatDraft) => void
  /** Carry the dialog's choices into a blank chat, unsent, to finish there. */
  onOpenFull?: (draft: NewChatDraft) => void
}

/** The id an injected composer action (the voice worker's mic) is handed
 *  before the chat exists; dictation types into the focused field. */
const DIALOG_ACTION_SESSION = 'new-chat-dialog'

const offeredIds = (options: ModelOption[]) =>
  new Set(options.map((option) => option.id))

/** The model the dialog opens on: the last one used when it is still
 *  offered, else the first in the catalogue. */
function startingModel(options: ModelOption[]): ModelId | null {
  const offered = offeredIds(options)
  const last = loadLastModel(offered)
  if (last && offered.has(last)) return last
  return options[0]?.id ?? null
}

/**
 * New chat as one decision, Conductor-style: pick the project, say what to
 * work on, pick the model, press Create. The chat is created with the first
 * message already on its way, so the composer never shows an empty draft.
 *
 * Every row is a control the chat already has (the directory picker, the
 * agent profile picker and the model picker from the composer), so a choice
 * made here is the same choice the chat would have offered one step later.
 */
export function NewChatDialog({
  open,
  onOpenChange,
  modelOptions,
  catalogLoading,
  onCreate,
  onOpenFull,
}: NewChatDialogProps) {
  const [text, setText] = useState('')
  const sendKey = useSendKey()
  // The send key's modifier caps (⌘, ⌥ or ⇧), shown ahead of the Enter cap.
  const sendModifiers = formatBinding(sendBinding(sendKey)).slice(0, -1)
  const [attachments, setAttachments] = useState<Attachment[]>([])
  const [model, setModel] = useState<ModelId | null>(null)
  const [thinkingLevel, setThinkingLevel] = useState<ThinkingLevel>(
    DEFAULT_THINKING_LEVEL,
  )
  const [workingDir, setWorkingDir] = useState<string | null>(null)
  const [noProject, setNoProject] = useState(false)
  const [agentProfile, setAgentProfile] = useState<AgentProfileSnapshot>()
  const [systemPrompt, setSystemPrompt] = useState<SystemPromptState>(
    DEFAULT_SYSTEM_PROMPT_STATE,
  )
  const textareaRef = useRef<HTMLTextAreaElement>(null)
  // The model new chats start on, in whichever harness, until the person picks
  // another or an agent profile brings its own.
  const real = getDefaultBackend().id === 'real'
  const chatSettings = useChatSettings(real && open)
  const projects = useChatProjects(real && open)
  const catalog = useHarnessCatalog(useChatCapabilities(real && open).harnesses)
  /** The harness's last answer, and the folder it is for. */
  const [answer, setAnswer] = useState<{
    id: string
    start: NewChatStart | null
  } | null>(null)
  const [picked, setPicked] = useState<ModelSelection | null>(null)
  /** Chosen in the picker below before that: then it is theirs too. */
  const [touched, setTouched] = useState(false)
  const seat = useCallback(
    (id: string, start: NewChatStart | null) => setAnswer({ id, start }),
    [],
  )
  const unscoped = noProject && !workingDir
  const place = `folder:${workingDir ?? (unscoped ? NO_PROJECT : '')}`
  const asking = useNewChatStart({
    chat:
      open && !agentProfile?.model
        ? {
            id: place,
            root: workingDir ?? undefined,
            projectId: unscoped ? NO_PROJECT : undefined,
          }
        : null,
    settings: chatSettings,
    projects,
    catalog,
    seat,
  })
  const byDefault = answer?.id === place ? answer.start : null
  // Another harness may take no agent profiles, as in its chats.
  const profilesOn = ({ selection }: NewChatStart) =>
    takesProfiles(catalog, selection.harness)
  const level =
    byDefault && profilesOn(byDefault)
      ? agentProfile?.reasoningEffort
      : undefined
  const start: NewChatStart | null = agentProfile?.model
    ? null
    : picked
      ? { selection: picked }
      : byDefault && !touched
        ? {
            selection: level
              ? atEffort(byDefault.selection, level)
              : byDefault.selection,
          }
        : null
  // For a moment after opening: what it starts on is not known yet.
  const waiting = asking && !picked && !touched
  const withProfiles = !start || profilesOn(start)
  const why = useSelectionNote(start?.selection ?? null, catalog)

  // Each opening starts from the user's last choices, not from the
  // previous dialog's leftovers.
  useEffect(() => {
    if (!open) {
      // Cleared on close, not on open: the picker's own default pick lands
      // while the dialog opens and must not be wiped behind it.
      setAgentProfile(undefined)
      setSystemPrompt(DEFAULT_SYSTEM_PROMPT_STATE)
      setPicked(null)
      setAnswer(null)
      setTouched(false)
      return
    }
    setText('')
    setAttachments([])
    setModel(startingModel(modelOptions))
    setThinkingLevel(
      loadLastThinkingLevel(offeredIds(modelOptions)) ?? DEFAULT_THINKING_LEVEL,
    )
    // A last new chat set to "No project" makes this one start without a
    // folder too; otherwise the most recent folder.
    const startUnscoped = loadNewChatNoProject()
    setNoProject(startUnscoped)
    setWorkingDir(startUnscoped ? null : (recentFolderPaths()[0] ?? null))
  }, [open, modelOptions])

  // A profile brings its model and reasoning effort, as it does in the
  // composer; the pickers below still have the last word.
  const changeAgentProfile = (
    next: AgentProfileSnapshot | undefined,
    options?: AgentProfileChangeOptions,
  ) => {
    setAgentProfile(next)
    if (!next) return
    // What was picked stays, unless the profile brings a model of its own.
    const effort =
      next.reasoningEffort ??
      (options?.keepThinkingLevel ? undefined : DEFAULT_THINKING_LEVEL)
    setPicked((was) =>
      !was || next.model ? null : effort ? atEffort(was, effort) : was,
    )
    if (next.model) setModel(next.model)
    if (effort) setThinkingLevel(effort)
  }

  // A catalogue that arrives after the dialog opened fills an empty pick.
  useEffect(() => {
    if (open && model === null && modelOptions.length > 0) {
      setModel(startingModel(modelOptions))
    }
  }, [open, model, modelOptions])

  // The voice worker's mic (and any other injected composer action), the
  // same component the composer's toolbar mounts. Dictation types into the
  // field that had focus, so it lands in the prompt below.
  const extActions = useExtComposerActions()
  const actions = useMemo(() => {
    const nodes = [...extActions]
      .sort((a, b) => a.id.localeCompare(b.id))
      .map(({ id, render: Action }) => (
        <Action
          key={id}
          sessionId={DIALOG_ACTION_SESSION}
          isStreaming={false}
        />
      ))
    // No voice worker yet: the ADE's stand-in mic sets it up.
    if (!extActions.some((action) => action.id === VOICE_ACTION_ID)) {
      nodes.unshift(<VoiceSetupMic key="voice-setup" />)
    }
    return nodes
  }, [extActions])

  const attach = (next: Attachment[]) => {
    if (next.length > 0) {
      setAttachments((current) => [...current, ...withOwnNames(next, current)])
    }
    textareaRef.current?.focus()
  }

  const draft = (): NewChatDraft => ({
    text: text.trim(),
    model,
    thinkingLevel,
    ...(start ? { start: { from: start, picked: picked !== null } } : {}),
    workingDir,
    ...(unscoped ? { noProject: true } : {}),
    agentProfile: withProfiles ? agentProfile : undefined,
    systemPrompt,
    attachments,
  })

  const ready = text.trim().length > 0 && !waiting
  const create = () => {
    if (!ready) return
    onCreate(draft())
    onOpenChange(false)
  }
  const openFull = () => {
    onOpenFull?.(draft())
    onOpenChange(false)
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        aria-describedby={undefined}
        className="flex w-[min(56rem,calc(100vw-2rem))] max-w-none [--dialog-max-width:none] flex-col gap-0 overflow-visible bg-dialog-surface p-0 font-inter text-foreground ring-1 ring-dialog-edge"
        initialFocus={textareaRef}
      >
        <DialogTitle className="sr-only">New chat</DialogTitle>

        {/* Where: the project the chat works in, as a dropdown chip in the
 corner. The caret and the tooltip say it can be changed; the
 path lives in the tooltip so the chip stays one word wide. */}
        <div className="flex h-12 items-center gap-2 border-b border-border pr-12 pl-2">
          <DirectoryPicker
            value={workingDir}
            onChange={(dir) => {
              setNoProject(false)
              setWorkingDir(dir)
            }}
            noProject={{
              selected: noProject,
              onSelect: () => {
                setNoProject(true)
                setWorkingDir(null)
              },
            }}
            triggerAppearance="chip"
            emptyLabel="Choose folder"
            popoverAlign="start"
            className="max-w-[min(20rem,60vw)]"
          />
          {/* The way out to the full composer, beside the close button:
 what is typed and chosen here comes along, unsent. */}
          {onOpenFull ? (
            <IconButton
              label="Open as a full chat"
              tooltipSide="bottom"
              disabled={waiting}
              onClick={openFull}
              className="ml-auto"
            >
              <Maximize2 className="size-4" aria-hidden />
            </IconButton>
          ) : null}
        </div>

        {/* What: the first message. The Settings send key sends (Enter by
 default); every other Enter breaks a line natively. */}
        <textarea
          ref={textareaRef}
          name="new-chat-prompt"
          aria-label="What do you want to work on?"
          placeholder="What do you want to work on?"
          value={text}
          onChange={(event) => setText(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing) return
            if (isSendEvent(sendKey, event)) {
              event.preventDefault()
              create()
            }
          }}
          // A pasted screenshot or file attaches, as it does in the composer.
          onPaste={async (event) => {
            const files = Array.from(event.clipboardData.files)
            if (files.length === 0) return
            event.preventDefault()
            attach(await attachmentsFromFiles(files))
          }}
          rows={6}
          className="min-h-44 w-full resize-none bg-transparent px-4 py-3 text-sm leading-6 text-foreground outline-none placeholder:text-ink-ghost"
        />

        {attachments.length > 0 ? (
          <ul
            aria-label="Attachments"
            className="flex flex-wrap gap-1.5 px-4 pb-2"
          >
            {attachments.map((attachment) => (
              <li key={attachment.id}>
                <AttachmentChip
                  attachment={attachment}
                  appearance="composer"
                  onRemove={(id) =>
                    setAttachments((current) =>
                      current.filter((item) => item.id !== id),
                    )
                  }
                />
              </li>
            ))}
          </ul>
        ) : null}

        {/* How: the model, then the agent profile (the composer's order);
 then the composer's own tools — the mic, attach — and the one
 action. The row is the recording bar's containing block. */}
        <div className="new-chat-dialog-toolbar relative flex h-14 items-center justify-between gap-3 px-3">
          <div className="flex min-w-0 items-center gap-1">
            {start ? (
              <DefaultModelPicker
                selection={start.selection}
                onChange={setPicked}
                catalog={catalog}
                note={why}
                triggerAppearance="subtle"
                className="min-w-0 max-w-[18rem]"
              />
            ) : (
              <ModelPicker
                value={model}
                options={modelOptions}
                thinkingLevel={thinkingLevel}
                onChange={(next, level) => {
                  setTouched(true)
                  setModel(next)
                  if (level !== undefined) setThinkingLevel(level)
                }}
                onThinkingLevelChange={(next) => {
                  setTouched(true)
                  setThinkingLevel(next)
                }}
                loading={catalogLoading}
                showRefresh={false}
                triggerAppearance="subtle"
                className="min-w-0 max-w-[18rem]"
              />
            )}
            {withProfiles ? (
              <AgentProfilePicker
                systemPrompt={systemPrompt}
                onSystemPromptChange={setSystemPrompt}
                agentProfile={agentProfile}
                onAgentProfileChange={changeAgentProfile}
                preselectDefaultAgent
              />
            ) : null}
          </div>
          <div className="flex shrink-0 items-center gap-1">
            {actions}
            <AttachmentButton onAttach={attach} />
            <Button
              type="button"
              onClick={create}
              disabled={!ready}
              className="ml-1 pr-1.5"
            >
              Create
              {/* The send-key cap rides on the primary fill in its own ink. */}
              <span
                aria-hidden
                className="inline-flex h-5 min-w-5 items-center justify-center gap-0.5 rounded-md bg-primary-foreground/15 px-0.5 text-xs text-primary-foreground/80"
              >
                {sendModifiers.map((cap) => (
                  <span key={cap}>{cap}</span>
                ))}
                <CornerDownLeft className="size-4" />
              </span>
            </Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  )
}
