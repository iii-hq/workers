import uiClasses from '@iii-dev/console-ui/ui-classes'
import {
  ChevronRight,
  Ellipsis,
  FolderInput,
  Pencil,
  PenLine,
  Pin,
  PinOff,
  Trash2,
} from '@iii-workers/icons'
import type { CSSProperties, DragEvent } from 'react'
import { useRef, useState } from 'react'
import { ConversationDetailsDialog } from '@/components/chat/ConversationDetailsDialog'
import { HarnessMark } from '@/components/chat/HarnessMark'
import { modelNameFromId } from '@/components/chat/model-picker-presentation'
import { ProjectDot } from '@/components/projects/ProjectDot'
import {
  DropdownMenu,
  DropdownMenuRadioGroup,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import {
  ChatMenuContent,
  ChatMenuItem,
  ChatMenuRadioItem,
  ChatMenuSubContent,
  ChatMenuSubTrigger,
} from '@/components/ui/ChatMenu'
import { Pressable } from '@/components/ui/Pressable'
import { TreeItemAction } from '@/components/ui/TreeItemAction'
import { type ChatProject, NO_PROJECT, tildePath } from '@/lib/backend/projects'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import {
  isAttentionActivity,
  rowActivity,
  rowActivityLabel,
} from '@/lib/chat-row-activity'
import type { ConversationDetailsDraft } from '@/lib/conversation-details'
import { CONVERSATION_KIND_TAGS } from '@/lib/conversation-view'
import {
  DEFAULT_HARNESS_ID,
  type HarnessEntry,
  harnessEntry,
  useHarnessCatalog,
} from '@/lib/harnesses'
import type { NeedsYou } from '@/lib/needs-you'
import { shortAge } from '@/lib/short-age'
import { cn } from '@/lib/utils'
import type { Conversation, ConversationKind } from '@/types/chat'
import { ArrangeMenuItems } from './ArrangeMenu'
import { FolderHoverCard } from './FolderHoverCard'
import { MarqueeLabel } from './MarqueeLabel'
import { MenuSheetTitle } from './MenuSheetTitle'
import { RowSecondLine, RowStateGlyph } from './RowState'
import { rowPlace, rowState } from './row-state'
import { useLongPress } from './use-long-press'

interface ConversationRowProps {
  conversation: Conversation
  active: boolean
  onSelect: () => void
  onRename: (title: string) => void
  onRemove: () => void
  /** Whether the reader pinned this chat to the top of the list. */
  pinned?: boolean
  onTogglePin?: () => void
  /**
   * Drag to rearrange (pinned chats): the row is draggable, and `dropEdge`
   * draws where a dragged row would land.
   */
  reorder?: {
    dragging: boolean
    dropEdge?: 'before' | 'after'
    onDragStart: (event: DragEvent<HTMLDivElement>) => void
    onDragOver: (event: DragEvent<HTMLDivElement>) => void
    onDrop: (event: DragEvent<HTMLDivElement>) => void
    onDragEnd: () => void
    /** The keyboard way to rearrange: one step up or down, from the menu. */
    onMove: (step: -1 | 1) => void
    canMoveUp: boolean
    canMoveDown: boolean
  }
  /** Tree nesting level; 0 = root. Drives the shared tree indent. */
  depth?: number
  /** True when this row has nested sub-agent rows (renders a toggle caret). */
  hasChildren?: boolean
  /** True when this row's subtree is currently collapsed. */
  treeCollapsed?: boolean
  /** Some row in the list has a caret: a row without one keeps its column empty. */
  caretColumn?: boolean
  /** Toggle this row's subtree (only wired when `hasChildren`). */
  onToggleTree?: () => void
  /**
   * The kind this row is listed under, when the list mixes kinds and the
   * row needs telling apart. Omitted (or `user`) draws no tag.
   */
  kind?: ConversationKind
  /**
   * Save "Conversation details" (name, description, switch, project). Absent,
   * the dialog's name is all that is saved, through `onRename`.
   */
  onSaveDetails?: (draft: ConversationDetailsDraft) => Promise<void> | void
  /** The engine's chat projects: the details' Project select and "Move to project". */
  projects?: readonly ChatProject[]
  /** Move the conversation to a project, or `none` ("No project"). */
  onMoveToProject?: (projectId: string) => Promise<void> | void
  /** Show "Let the agent keep it up to date" in the details. */
  agentSwitch?: boolean
  /** The listed conversations: Details reads a sub-agent's account from its parent. */
  conversations?: readonly Conversation[]
  /** Its last turn finished while the reader was elsewhere (finished-unseen). */
  finishedUnseen?: boolean
  /** What waits unsent in its composer: its first words, or its files. */
  unsentText?: string
  /** Filed under Archived. */
  archived?: boolean
  /** Archive or unarchive from the row's menu. */
  onToggleArchive?: () => void
  /**
   * The chat's folder, for a chat with a folder but no project (under No
   * project): in a card while the title is hovered.
   */
  folder?: string
  /** What it waits for a person to decide, in one question. */
  needsYou?: NeedsYou
  /** The list is the whole phone page: a tile, larger lines, touch targets. */
  narrow?: boolean
  /** The row's heading doesn't say which folder it is in. */
  showFolder?: boolean
}

/** The harness that runs a chat: its mark leads the row. */
function useHarness(conversation: Conversation): HarnessEntry {
  const caps = useKnownChatCapabilities()
  const catalog = useHarnessCatalog(caps.harnesses)
  const id =
    conversation.harness ??
    (conversation.draft ? catalog.default : DEFAULT_HARNESS_ID)
  return harnessEntry(catalog, caps.harnesses ? id : DEFAULT_HARNESS_ID)
}

// viewport: phone chrome — some parts of the menu show only where it is a
// bottom sheet (the current project, a project's folder); see
// viewport-breakpoint-conformance.test.ts.

/**
 * A chat in the list. Its own row has two lines: who runs it, its title and
 * age, then its state in words or where it runs. A sub-agent is one line under
 * the chat that started it, led by its state.
 */
export function ConversationRow({
  conversation,
  active,
  onSelect,
  onRename,
  onRemove,
  pinned = false,
  onTogglePin,
  reorder,
  depth = 0,
  hasChildren = false,
  treeCollapsed = false,
  caretColumn = false,
  onToggleTree,
  kind,
  onSaveDetails,
  projects,
  onMoveToProject,
  agentSwitch = false,
  conversations,
  finishedUnseen = false,
  unsentText,
  archived = false,
  onToggleArchive,
  folder,
  needsYou,
  narrow = false,
  showFolder = true,
}: ConversationRowProps) {
  // "Conversation details" opens a centred dialog (the row is too narrow to
  // edit a whole title in place); the dialog hands focus back to the row.
  const [renaming, setRenaming] = useState(false)
  const [menuOpen, setMenuOpen] = useState(false)
  const rowRef = useRef<HTMLDivElement>(null)

  const activity = rowActivity(conversation, { depth, finishedUnseen })
  const activityLabel = rowActivityLabel(activity, conversation)
  const attention = isAttentionActivity(activity) || needsYou !== undefined
  const state = rowState(activity, conversation, needsYou)
  const harness = useHarness(conversation)
  const child = depth > 0
  const leadTitle = [
    needsYou?.text ?? activityLabel,
    // iii runs a chat unless another harness is named.
    harness.id === DEFAULT_HARNESS_ID ? null : `${harness.name} runs this chat`,
    conversation.agentProfile?.name,
  ]
    .filter(Boolean)
    .join(' · ')
  const place = rowPlace(conversation)
  const longPress = useLongPress(() => setMenuOpen(true), narrow)
  // An inactive sub-agent (done for now; the main agent can start it
  // again) reads quieter, so the live ones above it read first.
  const inactive = activity === 'inactive'
  const kindTag = kind ? CONVERSATION_KIND_TAGS[kind] : undefined
  const PinIcon = pinned ? PinOff : Pin
  const currentProject = conversation.projectId ?? NO_PROJECT
  const saveDetails = (draft: ConversationDetailsDraft) =>
    onSaveDetails
      ? onSaveDetails(draft)
      : draft.title.trim() && draft.title.trim() !== conversation.title
        ? onRename(draft.title.trim())
        : undefined

  return (
    // biome-ignore lint/a11y/useSemanticElements: row hosts nested menu/caret/pin <button>s; using a real <button> here would nest interactive elements.
    <div
      ref={rowRef}
      role="button"
      tabIndex={0}
      aria-current={active ? 'page' : undefined}
      // The name stays `open <title>` (how people and tests find a chat);
      // a state that needs them is its description, read after the name.
      aria-label={`open ${conversation.title}`}
      aria-description={
        [
          needsYou
            ? `needs you: ${needsYou.text}`
            : attention
              ? activityLabel.toLowerCase()
              : null,
          unsentText ? `not sent: ${unsentText}` : null,
        ]
          .filter(Boolean)
          .join(', ') || undefined
      }
      data-unsent-text={unsentText ? '' : undefined}
      // The title is a heading the model writes after the first ask, so
      // tests (the published quickstart) find a chat by its session id.
      data-conversation-id={conversation.id}
      className={uiClasses.treeItem}
      style={{ '--iii-ui-tree-depth': depth } as CSSProperties}
      data-menu-open={menuOpen || undefined}
      data-pinned={pinned || undefined}
      data-inactive={inactive || undefined}
      data-archived={archived || undefined}
      data-depth={depth}
      data-activity={activity}
      data-attention={attention || undefined}
      data-needs-you={needsYou?.kind}
      data-dragging={reorder?.dragging || undefined}
      data-drop={reorder?.dropEdge}
      draggable={reorder ? !renaming : undefined}
      {...longPress}
      onDragStart={reorder?.onDragStart}
      onDragOver={reorder?.onDragOver}
      onDrop={reorder?.onDrop}
      onDragEnd={reorder?.onDragEnd}
      onClick={() => !renaming && onSelect()}
      onDoubleClick={(e) => {
        if (!(e.target as HTMLElement).closest('button')) setRenaming(true)
      }}
      onKeyDown={(e) => {
        if (renaming || e.target !== e.currentTarget) return
        // ⌥↑ / ⌥↓ moves the chat, as Move up / Move down in its menu do.
        if (
          reorder &&
          e.altKey &&
          (e.key === 'ArrowUp' || e.key === 'ArrowDown')
        ) {
          e.preventDefault()
          const step = e.key === 'ArrowUp' ? -1 : 1
          if (step < 0 ? reorder.canMoveUp : reorder.canMoveDown) {
            reorder.onMove(step)
            // The row re-renders in its new place; keep the focus on it.
            requestAnimationFrame(() => rowRef.current?.focus())
          }
          return
        }
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault()
          onSelect()
        } else if (e.key === 'F2') {
          e.preventDefault()
          setRenaming(true)
        }
      }}
    >
      {reorder ? <span aria-hidden className="reorder-grip" /> : null}
      {/* A chat is led by who runs it, a sub-agent by what it is doing. */}
      <span
        className="conversation-row__lead"
        data-tile={narrow && !child ? '' : undefined}
        title={leadTitle}
      >
        {child ? (
          <RowStateGlyph glyph={state.glyph ?? 'check'} tone={state.tone} />
        ) : (
          <HarnessMark
            harness={harness}
            className={narrow ? 'size-4.5' : undefined}
          />
        )}
      </span>
      <span className="conversation-row__lines">
        <span className="conversation-row__first">
          {/* A long title fades at its right edge and slides into view while
              the row is hovered (MarqueeLabel), so the whole name is readable
              without widening the sidebar. */}
          {folder ? (
            /* A chat with a folder but no project names it on hover. */
            <FolderHoverCard
              folders={[folder]}
              trigger={
                <span data-chat-folder="" className="flex min-w-0 flex-1">
                  <MarqueeLabel className={uiClasses.treeItemLabel}>
                    {conversation.title}
                  </MarqueeLabel>
                </span>
              }
            />
          ) : (
            <MarqueeLabel className={uiClasses.treeItemLabel}>
              {conversation.title}
            </MarqueeLabel>
          )}
          {/* The trailing edge keeps every control where it was: the pin has its
 own place (on show while pinned, on hover otherwise), and the time
 and the ⋯ share one cell at the far right, the ⋯ taking the time's
 place on hover. Nothing slides under the pointer. */}
          <span className="conversation-row__trailing">
            {unsentText ? (
              <span title={`Not sent: ${unsentText}`}>
                <PenLine aria-hidden className="conversation-row__pen" />
              </span>
            ) : null}
            {kindTag ? (
              <span
                className={cn(
                  uiClasses.treeItemMeta,
                  'rounded-xs bg-muted px-1 font-mono',
                )}
                title={kindTag.title}
              >
                {kindTag.label}
              </span>
            ) : null}
            {/* Each control stops its click so the row does not also open. */}
            {onTogglePin && !narrow ? (
              <Tooltip>
                <TooltipTrigger
                  render={
                    /* The pin shortcut is a hover affordance for a pointer; touch
                 reaches Pin through the menu, so the shortcut drops off coarse
                 pointers. A pinned chat's pin stays on show, hovered or not. */
                    <TreeItemAction
                      data-row-pin=""
                      data-pointer={pinned ? undefined : 'fine'}
                      data-pinned-mark={pinned ? '' : undefined}
                      aria-label={`${pinned ? 'unpin' : 'pin'} ${conversation.title}`}
                      onClick={(e) => {
                        e.stopPropagation()
                        onTogglePin()
                      }}
                      onDoubleClick={(e) => e.stopPropagation()}
                      onKeyDown={(e) => e.stopPropagation()}
                    >
                      <Pin aria-hidden />
                    </TreeItemAction>
                  }
                />
                <TooltipContent side="bottom" sideOffset={8}>
                  {pinned ? 'Unpin' : 'Pin'}
                </TooltipContent>
              </Tooltip>
            ) : pinned ? (
              <Pin
                aria-hidden
                className="size-4 shrink-0"
                data-pinned-mark=""
              />
            ) : null}
            <span className="conversation-row__slot">
              <span className={uiClasses.treeItemMeta}>
                {shortAge(conversation.updatedAt)}
              </span>
              {/* biome-ignore lint/a11y/noStaticElementInteractions: a propagation boundary around the menu trigger, not a control. */}
              <span
                className="conversation-row__menu"
                onClick={(e) => e.stopPropagation()}
                onDoubleClick={(e) => e.stopPropagation()}
                onKeyDown={(e) => e.stopPropagation()}
              >
                <DropdownMenu open={menuOpen} onOpenChange={setMenuOpen}>
                  <Tooltip>
                    <TooltipTrigger
                      render={
                        /* The menu trigger is the one action that survives on
                     touch, so it carries the 48px coarse-pointer target. */
                        <DropdownMenuTrigger
                          render={<TreeItemAction touch />}
                          aria-label={`more actions for ${conversation.title}`}
                        >
                          <Ellipsis aria-hidden />
                        </DropdownMenuTrigger>
                      }
                    />
                    <TooltipContent side="bottom" sideOffset={8}>
                      More
                    </TooltipContent>
                  </Tooltip>
                  <ChatMenuContent
                    align="end"
                    sideOffset={6}
                    data-row-menu=""
                    className="min-w-44"
                  >
                    <MenuSheetTitle title={conversation.title} />
                    <ChatMenuItem onClick={() => setRenaming(true)}>
                      <Pencil aria-hidden />
                      Conversation details
                    </ChatMenuItem>
                    {projects && onMoveToProject && depth === 0 ? (
                      <DropdownMenuSub>
                        <ChatMenuSubTrigger>
                          <FolderInput aria-hidden />
                          Move to project
                          <span className="min-w-0 flex-1 truncate text-right text-sm text-ink-faint sm:hidden">
                            {projects.find(({ id }) => id === currentProject)
                              ?.name ?? 'No project'}
                          </span>
                        </ChatMenuSubTrigger>
                        <ChatMenuSubContent
                          data-row-menu=""
                          className="min-w-48"
                        >
                          <MenuSheetTitle
                            title="Move to project"
                            description={conversation.title}
                          />
                          <DropdownMenuRadioGroup
                            value={currentProject}
                            onValueChange={(value) => {
                              if (typeof value !== 'string') return
                              if (value !== currentProject) {
                                void Promise.resolve(
                                  onMoveToProject(value),
                                ).catch(() => undefined)
                              }
                            }}
                          >
                            {projects.map((project) => (
                              <ChatMenuRadioItem
                                key={project.id}
                                value={project.id}
                              >
                                <ProjectDot color={project.color} />
                                <span className="flex min-w-0 flex-col">
                                  <span className="truncate">
                                    {project.name}
                                  </span>
                                  {project.folders[0] ? (
                                    <span className="truncate font-mono text-xs text-ink-faint sm:hidden">
                                      {tildePath(project.folders[0])}
                                    </span>
                                  ) : null}
                                </span>
                              </ChatMenuRadioItem>
                            ))}
                            <DropdownMenuSeparator className="my-1.5" />
                            <ChatMenuRadioItem value={NO_PROJECT}>
                              No project
                            </ChatMenuRadioItem>
                          </DropdownMenuRadioGroup>
                        </ChatMenuSubContent>
                      </DropdownMenuSub>
                    ) : null}
                    <ChatMenuItem
                      disabled={!onTogglePin}
                      onClick={() => onTogglePin?.()}
                    >
                      <PinIcon aria-hidden />
                      {pinned ? 'Unpin' : 'Pin'}
                    </ChatMenuItem>
                    <ArrangeMenuItems
                      move={reorder}
                      archived={archived}
                      onToggleArchive={onToggleArchive}
                    />
                    <DropdownMenuSeparator className="my-1.5" />
                    <ChatMenuItem variant="destructive" onClick={onRemove}>
                      <Trash2 aria-hidden />
                      Delete
                    </ChatMenuItem>
                  </ChatMenuContent>
                </DropdownMenu>
              </span>
            </span>
          </span>
        </span>
        {child ? null : (
          <RowSecondLine
            state={state}
            place={place}
            model={
              conversation.model ? modelNameFromId(conversation.model) : null
            }
            narrow={narrow}
            showFolder={showFolder}
          />
        )}
      </span>
      {/* Last in the row, after the trailing cluster, so nothing that
 appears on hover can slide into the caret's place. */}
      {hasChildren ? (
        <Pressable
          className={uiClasses.treeItemCaret}
          aria-expanded={!treeCollapsed}
          aria-label={
            treeCollapsed ? 'expand sub-agents' : 'collapse sub-agents'
          }
          onClick={(e) => {
            e.stopPropagation()
            onToggleTree?.()
          }}
        >
          <ChevronRight aria-hidden />
        </Pressable>
      ) : caretColumn && !narrow ? (
        <span
          aria-hidden
          className={uiClasses.treeItemCaret}
          data-caret-placeholder=""
        />
      ) : null}
      <ConversationDetailsDialog
        open={renaming}
        conversation={conversation}
        onOpenChange={setRenaming}
        onSave={saveDetails}
        returnFocusTo={rowRef}
        projects={depth === 0 ? projects : undefined}
        agentSwitch={agentSwitch}
        conversations={conversations}
      />
    </div>
  )
}
