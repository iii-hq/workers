import { X } from '@iii-workers/icons'
import { useEffect, useId, useMemo, useRef, useState } from 'react'
import { DirectoryPicker } from '@/components/chat/DirectoryPicker'
import { Button } from '@/components/shadcn/button'
import { Checkbox } from '@/components/shadcn/checkbox'
import { Dialog } from '@/components/shadcn/dialog'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { refreshChatProjects, useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { useSkipPermissions } from '@/hooks/use-skip-permissions'
import {
  type AutocompactSetting,
  fieldTokens,
  formatTokens,
  parseAutocompactSetting,
  sameSetting,
} from '@/lib/autocompact'
import { getDefaultBackend } from '@/lib/backend'
import { useClaudeAccounts } from '@/lib/backend/claude-accounts'
import {
  type ChatProject,
  createProject,
  describeProjectError,
  normalizeFolder,
  PROJECT_COLORS,
  PROJECT_FOLDERS_MAX,
  PROJECT_NAME_MAX,
  type ProjectAccount,
  type ProjectColor,
  parseProjectAccount,
  parseProjectError,
  projectOf,
  tildePath,
  updateProject,
} from '@/lib/backend/projects'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { errText, isCallTimeout } from '@/lib/errors'
import {
  type ProjectSkipPermissions,
  parseProjectSkipPermissions,
  type SkipPermissionsMode,
} from '@/lib/skip-permissions'
import {
  draftPatches,
  parseToolSwitches,
  stillOnText,
  type ToolDraft,
  type ToolsPatch,
  withoutName,
} from '@/lib/tool-switches'
import { cn } from '@/lib/utils'
import type { Conversation } from '@/types/chat'
import { ProjectAccountSection } from './ProjectAccountSection'
import {
  type ProjectAutocompactMode,
  ProjectAutocompactSection,
} from './ProjectAutocompactSection'
import { ProjectDot } from './ProjectDot'
import { ProjectSkipPermissionsSection } from './ProjectSkipPermissionsSection'
import { ProjectToolsSection } from './ProjectToolsSection'

/**
 * A section the dialog can open on: the account (the Projects tab of Claude
 * Code accounts), and auto-compact (the overrides table, phase 3).
 */
export type ProjectDialogSection = 'account' | 'autocompact'

/** The size "Compact at" starts at when the project had none (§3.3.2). */
const AUTOCOMPACT_START = 160_000

export interface ProjectDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The project to edit; absent for "New project". */
  project?: ChatProject | null
  /** Every project on the engine (names and folders already taken). */
  projects: readonly ChatProject[]
  /** The conversations the folder rows count (roots; side chats left out). */
  conversations: readonly Pick<
    Conversation,
    'id' | 'workingDir' | 'projectId' | 'parentId' | 'draft'
  >[]
  /** Folders a new project starts with. */
  initialFolders?: readonly string[]
  onSaved?: (project: ChatProject, moved: number) => void
  /** The engine call; tests and stories replace it. */
  save?: typeof saveProject
  /** Open scrolled to this section, its first control focused. */
  initialSection?: ProjectDialogSection
}

/** Create or update, then re-read the store. */
export async function saveProject(input: {
  id?: string
  name: string
  color: ProjectColor
  folders: string[]
  bringExisting: boolean
  /** The Claude Code account (§4.3.2); left out when the engine has no accounts. */
  account?: ProjectAccount
  /** Auto-compact (§3.3.2); left out when the engine has no phase 3. */
  autocompact?: AutocompactSetting
  /**
   * Permission prompts (claude-code-skip-permissions §2); left out where the
   * section doesn't show (D8).
   */
  skipPermissions?: ProjectSkipPermissions
  /** The skills and MCP servers whose switch changes; left out when none does. */
  tools?: ToolsPatch
  /** Edit: what changed, so the update stays a patch. */
  changed?: {
    name: boolean
    color: boolean
    folders: boolean
    account?: boolean
    autocompact?: boolean
    skipPermissions?: boolean
  }
}): Promise<{ project: ChatProject; moved: number }> {
  const result = input.id
    ? await updateProject({
        id: input.id,
        ...(input.changed?.name !== false ? { name: input.name } : {}),
        ...(input.changed?.color !== false ? { color: input.color } : {}),
        ...(input.changed?.folders !== false
          ? { folders: input.folders, bring_existing: input.bringExisting }
          : {}),
        ...(input.account && input.changed?.account !== false
          ? { account: input.account }
          : {}),
        ...(input.autocompact && input.changed?.autocompact !== false
          ? { autocompact: input.autocompact }
          : {}),
        ...(input.skipPermissions && input.changed?.skipPermissions !== false
          ? { skip_permissions: input.skipPermissions }
          : {}),
        ...(input.tools ? { tools: input.tools } : {}),
      })
    : await createProject({
        name: input.name,
        color: input.color,
        folders: input.folders,
        bring_existing: input.bringExisting,
        ...(input.account ? { account: input.account } : {}),
        // `inherit` is the harness's default: a new project sends a choice.
        ...(input.autocompact && input.autocompact.mode !== 'inherit'
          ? { autocompact: input.autocompact }
          : {}),
        ...(input.skipPermissions
          ? { skip_permissions: input.skipPermissions }
          : {}),
        ...(input.tools ? { tools: input.tools } : {}),
      })
  void refreshChatProjects()
  return result
}

function plural(n: number): string {
  return n === 0
    ? 'none yet'
    : n === 1
      ? '1 conversation'
      : `${n} conversations`
}

interface Errors {
  name?: string
  folders?: string
  account?: string
  autocompact?: string
  skipPermissions?: string
  tools?: string
  /** The project is saved, "off everywhere else" is not. */
  stillOn?: string
  form?: string
}

/**
 * "New project" and "Edit project" (chat-projects §1.3.2): the name, one of
 * six colours, the folders (each with how many conversations it holds) and,
 * when some are there already, "Bring the N conversations…". The engine's
 * JSON errors land under the field they are about.
 */
export function ProjectDialog({
  open,
  onOpenChange,
  project: given,
  projects,
  conversations,
  initialFolders,
  onSaved,
  save = saveProject,
  initialSection,
}: ProjectDialogProps) {
  // Saved, but the dialog stays open for what is left: saving again changes
  // that project instead of creating a second one.
  const [saved, setSaved] = useState<ChatProject | null>(null)
  const project = saved ?? given
  const editing = Boolean(project)
  // §4.3.6: the account section only on an engine with the whole feature.
  const accounts = useClaudeAccounts(getDefaultBackend().id === 'real' && open)
  const withAccounts = accounts.gate === 'full'
  const [account, setAccount] = useState<ProjectAccount>({ mode: 'global' })
  const accountRef = useRef<HTMLElement>(null)
  const accountSectionRef = useRef<HTMLDivElement>(null)
  // §3.3.2: the auto-compact section, on an engine with phase 3 (D168).
  const realBackend = getDefaultBackend().id === 'real'
  const caps = useChatCapabilities(realBackend && open)
  const chatSettings = useChatSettings(realBackend && open)
  const withAutocompact = caps.autocompact
  const [autocompactMode, setAutocompactMode] =
    useState<ProjectAutocompactMode>('inherit')
  /** The size the field was seeded with, exact: untouched text keeps it. */
  const [autocompactSeed, setAutocompactSeed] = useState(AUTOCOMPACT_START)
  const [autocompactText, setAutocompactText] = useState(
    formatTokens(AUTOCOMPACT_START),
  )
  const autocompactRef = useRef<HTMLInputElement>(null)
  const autocompactFieldRef = useRef<HTMLInputElement>(null)
  const autocompactSectionRef = useRef<HTMLDivElement>(null)
  // claude-code-skip-permissions §5: Permission prompts, where the harness
  // has the setting and the engine has the claude-code harness (D8).
  const skip = useSkipPermissions(realBackend && open)
  const withSkipPermissions = skip.visible
  const [skipMode, setSkipMode] = useState<SkipPermissionsMode>('inherit')
  // Skills and MCP servers, on a harness that can switch them.
  const { toolSwitches } = useChatProjects(realBackend && open)
  const [toolDraft, setToolDraft] = useState<ToolDraft>({})
  const storedTools = useMemo(
    () => parseToolSwitches(project?.tools),
    [project?.tools],
  )
  const [name, setName] = useState('')
  const [color, setColor] = useState<ProjectColor>('blue')
  const [folders, setFolders] = useState<string[]>([])
  const [bring, setBring] = useState(true)
  const [errors, setErrors] = useState<Errors>({})
  const [saving, setSaving] = useState(false)
  // The project is saved and "off everywhere else" on its way: closing now
  // would hide that it failed.
  const [finishing, setFinishing] = useState(false)
  /** What "Try again" still has to do, for the form as it was saved. */
  const owed = useRef<{
    form: string
    project: ChatProject
    general: ToolsPatch
    why: string | null
  } | null>(null)
  const stillOn = () =>
    owed.current
      ? stillOnText(owed.current.general, owed.current.why)
      : undefined
  const nameRef = useRef<HTMLInputElement>(null)
  const ids = useId()

  // A save's answer belongs to the opening it was sent from: closed or opened
  // anew, the dialog shows something else by then.
  const opening = useRef(0)
  // biome-ignore lint/correctness/useExhaustiveDependencies: counts each opening and closing
  useEffect(
    () => () => {
      opening.current += 1
    },
    [open],
  )

  // biome-ignore lint/correctness/useExhaustiveDependencies: seeded once per open
  useEffect(() => {
    if (!open) return
    setSaved(null)
    setToolDraft({})
    setName(given?.name ?? '')
    setColor(given?.color ?? firstFreeColor(projects))
    setFolders(
      given?.folders.map(normalizeFolder) ??
        (initialFolders ?? []).map(normalizeFolder).filter(Boolean),
    )
    setBring(true)
    setAccount(parseProjectAccount(given?.account))
    const autocompact = parseAutocompactSetting(given?.autocompact)
    const seed =
      autocompact.mode === 'tokens' ? autocompact.tokens : AUTOCOMPACT_START
    setAutocompactMode(autocompact.mode)
    setAutocompactSeed(seed)
    setAutocompactText(formatTokens(seed))
    setSkipMode(parseProjectSkipPermissions(given?.skip_permissions).mode)
    setErrors({})
    setSaving(false)
    setFinishing(false)
    owed.current = null
  }, [open])

  // Opened on the auto-compact section: bring it into view.
  useEffect(() => {
    if (!open || initialSection !== 'autocompact' || !withAutocompact) return
    const frame = window.requestAnimationFrame(() =>
      autocompactSectionRef.current?.scrollIntoView?.({ block: 'nearest' }),
    )
    return () => window.cancelAnimationFrame(frame)
  }, [open, initialSection, withAutocompact])

  // Opened on the account section: bring it into view.
  useEffect(() => {
    if (!open || initialSection !== 'account' || !withAccounts) return
    const frame = window.requestAnimationFrame(() =>
      accountSectionRef.current?.scrollIntoView?.({ block: 'nearest' }),
    )
    return () => window.cancelAnimationFrame(frame)
  }, [open, initialSection, withAccounts])

  const roots = useMemo(
    () => conversations.filter((c) => !c.draft && !c.parentId && c.workingDir),
    [conversations],
  )
  const countIn = (folder: string) =>
    roots.filter((c) => projectOf(c.workingDir, [{ folders: [folder] }])).length
  /** Folders this save adds (all of them for a new project). */
  const added = folders.filter(
    (folder) => !project?.folders.some((f) => normalizeFolder(f) === folder),
  )
  // Only chats in no project yet: one set to No project stays out.
  const bringable = roots.filter(
    (c) =>
      !c.projectId && projectOf(c.workingDir, [{ folders: added }]) !== null,
  ).length

  const others = projects.filter((p) => p.id !== project?.id)

  const addFolder = (raw: string) => {
    const folder = normalizeFolder(raw)
    if (!folder) return
    setErrors((current) => ({ ...current, folders: undefined }))
    if (folders.includes(folder)) return
    const holder = others.find((p) =>
      p.folders.some((f) => normalizeFolder(f) === folder),
    )
    if (holder) {
      setErrors((current) => ({
        ...current,
        folders: `${tildePath(folder)} is already in “${holder.name}”`,
      }))
      return
    }
    if (folders.length >= PROJECT_FOLDERS_MAX) {
      setErrors((current) => ({
        ...current,
        folders: `A project holds up to ${PROJECT_FOLDERS_MAX} folders`,
      }))
      return
    }
    setFolders((current) => [...current, folder])
  }

  const validate = (): Errors => {
    const next: Errors = {}
    const trimmed = name.trim()
    const taken = trimmed
      ? others.find((p) => p.name.toLowerCase() === trimmed.toLowerCase())
      : undefined
    if (!trimmed) next.name = 'Name is required'
    // The engine's copy: the name the existing project has, whatever case
    // was typed (§1.3.2, harness `name_taken`).
    else if (taken) next.name = `A project named “${taken.name}” already exists`
    if (folders.length === 0) next.folders = 'Add at least one folder'
    return next
  }

  const submit = async () => {
    const found = validate()
    setErrors(found)
    if (found.name) {
      nameRef.current?.focus()
      return
    }
    if (found.folders) return
    let autocompact: AutocompactSetting | undefined
    if (withAutocompact) {
      if (autocompactMode === 'tokens') {
        // The field shows the size rounded: untouched, it is the exact one,
        // so a rename doesn't rewrite 123456 as 123000.
        const parsed = fieldTokens(autocompactText, autocompactSeed)
        if (!parsed.ok) {
          setErrors({ autocompact: parsed.error })
          autocompactFieldRef.current?.focus()
          return
        }
        autocompact = { mode: 'tokens', tokens: parsed.tokens }
      } else {
        autocompact = { mode: autocompactMode }
      }
    }
    const tools = draftPatches(toolDraft)
    const sentFrom = opening.current
    const stillHere = () => opening.current === sentFrom
    setSaving(true)
    try {
      const trimmed = name.trim()
      const fields = {
        name: trimmed,
        color,
        folders,
        bringExisting: bring && bringable > 0,
        ...(withAccounts ? { account } : {}),
        ...(autocompact ? { autocompact } : {}),
        ...(withSkipPermissions ? { skipPermissions: { mode: skipMode } } : {}),
        ...(tools.project ? { tools: tools.project } : {}),
      }
      const form = JSON.stringify({ ...fields, bringExisting: bring })
      const done = owed.current?.form === form ? owed.current.project : null
      const result = done
        ? { project: done, moved: 0 }
        : await save({
            id: project?.id,
            ...fields,
            changed: project
              ? {
                  name: trimmed !== project.name,
                  color: color !== project.color,
                  folders:
                    folders.join('\n') !==
                    project.folders.map(normalizeFolder).join('\n'),
                  ...(withAccounts
                    ? {
                        account:
                          JSON.stringify(account) !==
                          JSON.stringify(parseProjectAccount(project.account)),
                      }
                    : {}),
                  ...(autocompact
                    ? {
                        autocompact: !sameSetting(
                          autocompact,
                          parseAutocompactSetting(project.autocompact),
                        ),
                      }
                    : {}),
                  ...(withSkipPermissions
                    ? {
                        skipPermissions:
                          skipMode !==
                          parseProjectSkipPermissions(project.skip_permissions)
                            .mode,
                      }
                    : {}),
                }
              : undefined,
          })
      if (!done) onSaved?.(result.project, result.moved)
      // After the project: a name that is off everywhere and not yet on here
      // would be off here too.
      if (tools.general) {
        if (stillHere()) setFinishing(true)
        try {
          await chatSettings.setTools(tools.general)
        } catch (err) {
          if (!stillHere()) return
          const why = isCallTimeout(err)
            ? null
            : (parseProjectError(err)?.message ?? errText(err))
          owed.current = {
            form,
            project: result.project,
            general: tools.general,
            why,
          }
          setSaved(result.project)
          setErrors({ stillOn: stillOn() })
          return
        }
      }
      if (stillHere()) onOpenChange(false)
    } catch (err) {
      if (!stillHere()) return
      const shown = describeProjectError(err, { name, folders: added })
      setErrors({
        stillOn: stillOn(),
        [shown.field]: shown.message,
      })
      if (shown.field === 'name') nameRef.current?.focus()
      if (shown.field === 'autocompact') autocompactFieldRef.current?.focus()
    } finally {
      if (stillHere()) {
        setSaving(false)
        setFinishing(false)
      }
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => finishing || onOpenChange(next)}
    >
      <FormDialogContent
        className="w-[min(32rem,calc(100vw-2rem))] [--dialog-max-width:32rem]"
        initialFocus={
          initialSection === 'account' && withAccounts
            ? accountRef
            : initialSection === 'autocompact' && withAutocompact
              ? autocompactRef
              : nameRef
        }
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => e.stopPropagation()}
      >
        <form
          noValidate
          className="flex max-h-[min(44rem,calc(100dvh-2rem))] scroll-pb-20 flex-col gap-5 overflow-y-auto p-5"
          onSubmit={(e) => {
            e.preventDefault()
            void submit()
          }}
        >
          <div className="flex flex-col gap-1 pr-8">
            <FormDialogTitle>
              {editing ? 'Edit project' : 'New project'}
            </FormDialogTitle>
            <FormDialogDescription>
              Group folders and the chats started in them.
            </FormDialogDescription>
          </div>

          <div className="flex flex-col gap-2">
            <label
              htmlFor={`${ids}-name`}
              className="text-sm font-medium text-ink"
            >
              Name
            </label>
            {/* The field leads with the project's mark, so the colour picked
                below is seen where it will live: beside the name. */}
            <div className="relative">
              <ProjectDot
                color={color}
                className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2"
              />
              <input
                ref={nameRef}
                id={`${ids}-name`}
                name="project-name"
                value={name}
                placeholder="Acme web"
                maxLength={PROJECT_NAME_MAX}
                autoComplete="off"
                spellCheck={false}
                aria-invalid={errors.name ? true : undefined}
                aria-describedby={errors.name ? `${ids}-name-error` : undefined}
                onChange={(e) => {
                  setName(e.currentTarget.value)
                  if (errors.name) setErrors((c) => ({ ...c, name: undefined }))
                }}
                className="h-9 w-full rounded-md border border-input bg-transparent pr-3 pl-9 shadow-xs text-sm text-ink outline-none transition duration-(--motion-duration-control) placeholder:text-ink-ghost focus-visible:border-ink-faint focus-visible:ring-3 focus-visible:ring-ring/15 aria-invalid:border-alert/60 pointer-coarse:h-11 pointer-coarse:text-base"
              />
            </div>
            {errors.name ? (
              <p
                id={`${ids}-name-error`}
                role="alert"
                className="text-xs text-alert"
              >
                {errors.name}
              </p>
            ) : null}
          </div>

          <div className="flex flex-col gap-2">
            <span id={`${ids}-color`} className="text-sm font-medium text-ink">
              Colour
            </span>
            <div
              role="radiogroup"
              aria-labelledby={`${ids}-color`}
              className="flex flex-wrap items-center gap-1"
            >
              {PROJECT_COLORS.map((option) => {
                const selected = option.value === color
                return (
                  <Pressable
                    key={option.value}
                    role="radio"
                    aria-checked={selected}
                    aria-label={
                      selected ? `${option.label}, selected` : option.label
                    }
                    title={option.label}
                    onClick={() => setColor(option.value)}
                    className={cn(
                      'flex size-8 items-center justify-center rounded-md transition duration-(--motion-duration-control) pointer-coarse:size-11',
                      selected
                        ? 'bg-surface-selected ring-1 ring-ink-faint/40'
                        : 'hover:bg-surface-hover',
                    )}
                  >
                    <ProjectDot color={option.value} size="swatch" />
                  </Pressable>
                )
              })}
            </div>
          </div>

          <div className="flex flex-col gap-2">
            <span
              id={`${ids}-folders`}
              className="text-sm font-medium text-ink"
            >
              Folders
            </span>
            <ul
              aria-labelledby={`${ids}-folders`}
              className="flex flex-col divide-y divide-border overflow-hidden rounded-lg border border-border"
            >
              {folders.map((folder) => (
                <li
                  key={folder}
                  className="flex min-h-10 items-center gap-2.5 pr-1 pl-3"
                >
                  <ProjectDot color={color} />
                  <span
                    data-keep-mono=""
                    className="min-w-0 flex-1 truncate font-mono text-xs text-ink"
                    title={folder}
                  >
                    {tildePath(folder)}
                  </span>
                  <span className="shrink-0 text-xs text-ink-faint tabular-nums">
                    {plural(countIn(folder))}
                  </span>
                  <IconButton
                    label={`Remove ${tildePath(folder)}`}
                    tooltip="Remove folder"
                    onClick={() =>
                      setFolders((current) =>
                        current.filter((f) => f !== folder),
                      )
                    }
                  >
                    <X aria-hidden className="size-4" />
                  </IconButton>
                </li>
              ))}
              <li className="flex min-h-10 items-center px-1">
                <DirectoryPicker
                  value={null}
                  onChange={addFolder}
                  triggerAppearance="chip"
                  emptyLabel="Add folder"
                  popoverAlign="start"
                />
              </li>
            </ul>
            {errors.folders ? (
              <p role="alert" className="text-xs text-alert">
                {errors.folders}
              </p>
            ) : null}
          </div>

          {bringable > 0 ? (
            <div className="flex items-center gap-2.5 text-sm text-foreground">
              <Checkbox
                id={`${ids}-bring`}
                checked={bring}
                onCheckedChange={(checked) => setBring(checked === true)}
              />
              <label htmlFor={`${ids}-bring`}>
                {`Bring the ${bringable} ${bringable === 1 ? 'conversation' : 'conversations'} already in these folders`}
              </label>
            </div>
          ) : null}

          {withAccounts ? (
            <div ref={accountSectionRef}>
              <ProjectAccountSection
                value={account}
                onChange={(next) => {
                  setAccount(next)
                  if (errors.account) {
                    setErrors((c) => ({ ...c, account: undefined }))
                  }
                }}
                data={accounts}
                error={errors.account}
                firstRef={accountRef}
              />
            </div>
          ) : null}

          {withSkipPermissions ? (
            <ProjectSkipPermissionsSection
              mode={skipMode}
              onModeChange={(next) => {
                setSkipMode(next)
                if (errors.skipPermissions) {
                  setErrors((c) => ({ ...c, skipPermissions: undefined }))
                }
              }}
              globalSkip={skip.skipPermissions}
              error={errors.skipPermissions}
            />
          ) : null}

          {withAutocompact ? (
            <div ref={autocompactSectionRef}>
              <ProjectAutocompactSection
                mode={autocompactMode}
                text={autocompactText}
                onModeChange={(next) => {
                  setAutocompactMode(next)
                  if (errors.autocompact) {
                    setErrors((c) => ({ ...c, autocompact: undefined }))
                  }
                }}
                onTextChange={(next) => {
                  setAutocompactText(next)
                  if (errors.autocompact) {
                    setErrors((c) => ({ ...c, autocompact: undefined }))
                  }
                }}
                global={
                  chatSettings.loaded ? chatSettings.autocompact : undefined
                }
                stored={autocompactSeed}
                error={errors.autocompact}
                choiceRef={autocompactRef}
                fieldRef={autocompactFieldRef}
              />
            </div>
          ) : null}

          {toolSwitches.length > 0 ? (
            <ProjectToolsSection
              kinds={toolSwitches}
              stored={storedTools}
              draft={toolDraft}
              onChoose={(row, choice) => {
                setToolDraft((current) => ({
                  ...current,
                  [row.key]: { kind: row.kind, name: row.name, choice },
                }))
                // Another choice for a name settles what was owed for it alone.
                const general =
                  owed.current &&
                  withoutName(owed.current.general, row.kind, row.name)
                owed.current =
                  owed.current && general ? { ...owed.current, general } : null
                const left = stillOn()
                setErrors((c) => ({ ...c, tools: undefined, stillOn: left }))
              }}
              general={chatSettings.loaded ? chatSettings.tools : undefined}
              generalFailed={chatSettings.failed}
              onRetryGeneral={chatSettings.retry}
              error={errors.tools}
              stillOn={errors.stillOn}
              saving={saving}
            />
          ) : null}

          {errors.form ? (
            <p role="alert" className="text-sm text-alert">
              {errors.form}
            </p>
          ) : null}

          <div className="sticky -bottom-5 -mx-5 -mb-5 mt-1 flex items-center justify-end gap-2 border-t border-border bg-dialog-surface px-5 py-4">
            <Button
              size="lg"
              type="button"
              variant="secondary"
              disabled={finishing}
              onClick={() => onOpenChange(false)}
            >
              Cancel
            </Button>
            <Button size="lg" type="submit" disabled={saving}>
              {editing ? 'Save' : 'Create project'}
            </Button>
          </div>
        </form>
      </FormDialogContent>
    </Dialog>
  )
}

/** A new project takes the first colour no project uses yet. */
function firstFreeColor(projects: readonly ChatProject[]): ProjectColor {
  const used = new Set(projects.map((p) => p.color))
  return PROJECT_COLORS.find((c) => !used.has(c.value))?.value ?? 'blue'
}
