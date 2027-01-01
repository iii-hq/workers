import uiClasses from '@iii-dev/console-ui/ui-classes'
import {
  ChevronRight,
  Ellipsis,
  FolderInput,
  Pencil,
  PenLine,
  Pin,
  PinOff,
  RefreshCw,
  Trash2,
} from '@iii-workers/icons'
import type { CSSProperties, DragEvent } from 'react'
import { useRef, useState } from 'react'
import { ConversationDetailsDialog } from '@/components/chat/ConversationDetailsDialog'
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
import { DotMatrix } from '@/components/ui/DotMatrix'
import { Pressable } from '@/components/ui/Pressable'
import { TreeItemAction } from '@/components/ui/TreeItemAction'
import { useMediaQuery } from '@/hooks/use-media-query'
import { type ChatProject, NO_PROJECT } from '@/lib/backend/projects'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { startChatDrag } from '@/lib/chat-drag'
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
import { shortAge } from '@/lib/short-age'
import { regenerateTitle, useTitleWriting } from '@/lib/title-regeneration'
import { cn } from '@/lib/utils'
import type { Conversation, ConversationKind } from '@/types/chat'
import { ArrangeMenuItems } from './ArrangeMenu'
import { FolderHoverCard } from './FolderHoverCard'
import { RowTitle } from './RowTitle'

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
   * Drag to rearrange (pinned chats), beside the drag into a chat every row
   * has. `dropEdge` draws where a dragged row would land.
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
   * Save "Conversation details" (name, project). Absent,
   * the dialog's name is all that is saved, through `onRename`.
   */
  onSaveDetails?: (draft: ConversationDetailsDraft) => Promise<void> | void
  /** The engine's chat projects: the details' Project select and "Move to project". */
  projects?: readonly ChatProject[]
  /** Move the conversation to a project, or `none` ("No project"). */
  onMoveToProject?: (projectId: string) => Promise<void> | void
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
}

/**
 * The harness that runs a chat, when it is one to name (chat harnesses D7):
 * any harness but iii, the default (whose own mark is the dot grid every
 * row already wears). A sub-agent names its harness only when it differs
 * from its parent's, so a Claude Code chat's children do not repeat it.
 */
function useHarnessMark(
  conversation: Conversation,
  depth: number,
  conversations: readonly Conversation[] | undefined,
): HarnessEntry | null {
  const caps = useKnownChatCapabilities()
  const catalog = useHarnessCatalog(caps.harnesses)
  if (!caps.harnesses) return null
  const id =
    conversation.harness ??
    (conversation.draft ? catalog.default : DEFAULT_HARNESS_ID)
  if (id === DEFAULT_HARNESS_ID) return null
  if (depth > 0) {
    const parent = conversations?.find((c) => c.id === conversation.parentId)
    if ((parent?.harness ?? DEFAULT_HARNESS_ID) === id) return null
  }
  return harnessEntry(catalog, id)
}

/** Conversation tree row: title, quiet metadata, and a row menu on hover. */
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
  conversations,
  finishedUnseen = false,
  unsentText,
  archived = false,
  onToggleArchive,
  folder,
}: ConversationRowProps) {
  // "Conversation details" opens a centred dialog (the row is too narrow to
  // edit a whole title in place); the dialog hands focus back to the row.
  const [renaming, setRenaming] = useState(false)
  const [menuOpen, setMenuOpen] = useState(false)
  const rowRef = useRef<HTMLDivElement>(null)

  // The lead says what the chat is doing (the dot matrix, chat-row-activity).
  // Who runs it is named in the lead's tooltip and shown once per section
  // when the list is grouped by harness; a mark on every row was noise.
  const activity = rowActivity(conversation, { depth, finishedUnseen })
  const activityLabel = rowActivityLabel(activity, conversation)
  const attention = isAttentionActivity(activity)
  const harnessMark = useHarnessMark(conversation, depth, conversations)
  const glyphTitle = [
    activityLabel,
    harnessMark ? `${harnessMark.name} runs this chat` : null,
    conversation.agentProfile?.name,
  ]
    .filter(Boolean)
    .join(' · ')
  // An inactive sub-agent (done for now; the main agent can start it
  // again) reads quieter, so the live ones above it read first.
  const inactive = activity === 'inactive'
  const kindTag = kind ? CONVERSATION_KIND_TAGS[kind] : undefined
  const PinIcon = pinned ? PinOff : Pin
  const currentProject = conversation.projectId ?? NO_PROJECT
  const titleWriting = useTitleWriting(conversation)
  const canRegenerate =
    useKnownChatCapabilities().regenerateTitle &&
    depth === 0 &&
    !conversation.parentId &&
    !conversation.draft
  const rowTitle = (
    <RowTitle
      title={conversation.title}
      writing={titleWriting}
      className={uiClasses.treeItemLabel}
    />
  )
  const saveDetails = (draft: ConversationDetailsDraft) =>
    onSaveDetails
      ? onSaveDetails(draft)
      : draft.title.trim() && draft.title.trim() !== conversation.title
        ? onRename(draft.title.trim())
        : undefined
  // A long press on a phone opens or scrolls, and has no chat beside the list.
  const touch = useMediaQuery('(pointer: coarse)')
  const handleDragStart = (event: DragEvent<HTMLDivElement>) => {
    // React also brings up drags begun in the row's own dialog and menu.
    if (event.target !== event.currentTarget) return
    reorder?.onDragStart(event)
    // After `reorder`, which allows only its move: a chat takes a copy.
    event.dataTransfer.effectAllowed = reorder ? 'copyMove' : 'copy'
    startChatDrag(event.dataTransfer, conversation.id)
  }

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
          attention ? activityLabel.toLowerCase() : null,
          unsentText ? `not sent: ${unsentText}` : null,
        ]
          .filter(Boolean)
          .join(', ') || undefined
      }
      data-unsent-text={unsentText ? '' : undefined}
      // The title is a heading the model writes after the first ask, so
      // tests (the published quickstart) find a chat by its session id.
      data-conversation-id={conversation.id}
      aria-busy={titleWriting || undefined}
      className={uiClasses.treeItem}
      style={{ '--iii-ui-tree-depth': depth } as CSSProperties}
      data-menu-open={menuOpen || undefined}
      data-pinned={pinned || undefined}
      data-inactive={inactive || undefined}
      data-archived={archived || undefined}
      data-depth={depth}
      data-activity={activity}
      data-attention={attention || undefined}
      data-dragging={reorder?.dragging || undefined}
      data-drop={reorder?.dropEdge}
      draggable={!renaming && (reorder !== undefined || !touch)}
      onDragStart={handleDragStart}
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
      {/* The lead, where the eye starts reading the row: the state, as a dot
 matrix in its colour, moving while the agent works. */}
      <span className="conversation-row__status" title={glyphTitle}>
        <DotMatrix activity={activity} />
      </span>
      {/* A long title fades at its right edge and slides into view while the
 row is hovered (MarqueeLabel), so the whole name is readable
 without widening the sidebar. */}
      {folder ? (
        /* A chat with a folder but no project names it on hover. */
        <FolderHoverCard
          folders={[folder]}
          trigger={
            <span data-chat-folder="" className="flex min-w-0 flex-1">
              {rowTitle}
            </span>
          }
        />
      ) : (
        rowTitle
      )}
      {/* The trailing edge keeps every control where it was: the pin has its
 own place (on show while pinned, on hover otherwise), and the time
 and the ⋯ share one cell at the far right, the ⋯ taking the time's
 place on hover. Nothing slides under the pointer. */}
      <span className="conversation-row__trailing">
        {unsentText ? (
          <span title={`Not sent: ${unsentText}`}>
            <PenLine aria-hidden className="unsent-chat-row__pen" />
          </span>
        ) : null}
        {kindTag ? (
          <span
            className={cn(
              uiClasses.treeItemMeta,
              'rounded-xs bg-surface px-1 font-mono',
            )}
            title={kindTag.title}
          >
            {kindTag.label}
          </span>
        ) : null}
        {/* Each control stops its click so the row does not also open. */}
        {onTogglePin ? (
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
            className="conversation-row__pinned size-4 shrink-0"
            data-pinned-mark=""
          />
        ) : null}
        <span className="conversation-row__slot">
          <span className={uiClasses.treeItemMeta}>
            {shortAge(conversation.updatedAt)}
          </span>
          {/* biome-ignore lint/a11y/noStaticElementInteractions: a propagation boundary around the menu trigger, not a control. */}
          <span
            className="inline-flex"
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
                <ChatMenuItem onClick={() => setRenaming(true)}>
                  <Pencil aria-hidden />
                  Conversation details
                </ChatMenuItem>
                {canRegenerate ? (
                  <ChatMenuItem
                    disabled={titleWriting}
                    onClick={() => void regenerateTitle(conversation.id)}
                  >
                    <RefreshCw aria-hidden />
                    {titleWriting ? 'Regenerating…' : 'Regenerate title'}
                  </ChatMenuItem>
                ) : null}
                {projects && onMoveToProject && depth === 0 ? (
                  <DropdownMenuSub>
                    <ChatMenuSubTrigger>
                      <FolderInput aria-hidden />
                      Move to project
                    </ChatMenuSubTrigger>
                    <ChatMenuSubContent data-row-menu="" className="min-w-48">
                      <DropdownMenuRadioGroup
                        value={currentProject}
                        onValueChange={(value) => {
                          if (typeof value !== 'string') return
                          if (value !== currentProject) {
                            void Promise.resolve(onMoveToProject(value)).catch(
                              () => undefined,
                            )
                          }
                        }}
                      >
                        {projects.map((project) => (
                          <ChatMenuRadioItem
                            key={project.id}
                            value={project.id}
                          >
                            <ProjectDot color={project.color} />
                            <span className="truncate">{project.name}</span>
                          </ChatMenuRadioItem>
                        ))}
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
      ) : caretColumn ? (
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
        conversations={conversations}
      />
    </div>
  )
}
