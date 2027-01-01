import uiClasses from '@iii-dev/console-ui/ui-classes'
import {
  Archive,
  ArchiveRestore,
  ChevronRight,
  Ellipsis,
  FolderInput,
  Pencil,
  Pin,
  PinOff,
  RefreshCw,
  Trash2,
  X,
} from '@iii-workers/icons'
import type { CSSProperties, DragEvent } from 'react'
import { type ComponentProps, use, useRef, useState } from 'react'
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
import { Pressable } from '@/components/ui/Pressable'
import { TreeItemAction } from '@/components/ui/TreeItemAction'
import { useMediaQuery } from '@/hooks/use-media-query'
import { type ChatProject, NO_PROJECT } from '@/lib/backend/projects'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { startChatDrag } from '@/lib/chat-drag'
import { rowActivity, rowActivityLabel } from '@/lib/chat-row-activity'
import { rowStatus, spokenRowStatus } from '@/lib/chat-row-status'
import type { ConversationDetailsDraft } from '@/lib/conversation-details'
import { CONVERSATION_KIND_TAGS } from '@/lib/conversation-view'
import { regenerateTitle, useTitleWriting } from '@/lib/title-regeneration'
import { cn } from '@/lib/utils'
import type { Conversation, ConversationKind } from '@/types/chat'
import { ArrangeMenuItems } from './ArrangeMenu'
import {
  COMPACT_ROW_VIEW,
  type ConversationRowView,
  conversationThread,
} from './conversation-thread'
import { ListedConversations } from './listed-conversations'
import { SidebarThreadRow } from './thread-row/SidebarThreadRow'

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
  /** Some one-line row ends in a caret: those without one keep its column empty. */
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
  /** Its last turn finished while the reader was elsewhere (finished-unseen). */
  finishedUnseen?: boolean
  /** The chat was opened since its last turn failed. */
  failureSeen?: boolean
  /** Filed under Archived. */
  archived?: boolean
  /** Archive or unarchive from the row's menu. */
  onToggleArchive?: () => void
  /** What waits unsent in its composer: its first words, or its files. */
  unsentText?: string
  /** `keyboard`: the button had the focus, and is gone with the draft. */
  onDiscardDraft?: (keyboard: boolean) => void
  /** Files dropped on the row, for the chat's composer. */
  onDropFiles?: (files: File[]) => void
  /** How the list draws it; one line when it says nothing. */
  view?: ConversationRowView
}

/**
 * A chat in the list: T3 Code's thread row, with what the list adds to it (the
 * sub-agent caret, the pin and ⋯ controls, rearranging, the details dialog).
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
  finishedUnseen = false,
  failureSeen = false,
  archived = false,
  onToggleArchive,
  unsentText,
  onDiscardDraft,
  onDropFiles,
  view = COMPACT_ROW_VIEW,
}: ConversationRowProps) {
  // "Conversation details" opens a centred dialog (the row is too narrow to
  // edit a whole title in place); the dialog hands focus back to the row.
  const [renaming, setRenaming] = useState(false)
  /* The dialog is there from its first opening on, for its way out too. */
  const [detailsUsed, setDetailsUsed] = useState(false)
  if (renaming && !detailsUsed) setDetailsUsed(true)
  const [menuOpen, setMenuOpen] = useState(false)
  /* Where a right-click opened the menu; else it hangs from its ⋯. */
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null)
  const rowRef = useRef<HTMLDivElement>(null)

  const thread = conversationThread(conversation, {
    depth,
    finishedUnseen,
    failureSeen,
    runningSubagentCount: view.runningSubagentCount,
  })
  const activity = rowActivity(conversation, { depth, finishedUnseen })
  const activityLabel = rowActivityLabel(activity, conversation)
  // A failure that was looked at rests, as a finish does.
  const status =
    activity === 'error' && failureSeen ? null : rowStatus(activity)
  const { project } = view
  const handedOffFrom = thread.providerInstanceHistory
  const kindTag = kind ? CONVERSATION_KIND_TAGS[kind] : undefined
  const PinIcon = pinned ? PinOff : Pin
  const currentProject = conversation.projectId ?? NO_PROJECT
  const titleWriting = useTitleWriting(conversation)
  const canRegenerate =
    useKnownChatCapabilities().regenerateTitle &&
    depth === 0 &&
    !conversation.parentId &&
    !conversation.draft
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

  /* Pin and archive are hover shortcuts for a pointer; touch reaches them
     through the menu. A pinned chat's pin stands beside its title instead. On
     one line the title keeps its half of a narrow list, where a careless click
     lands, so pinning is only in the menu there. */
  const card = view.variant === 'card'
  const pinShortcut =
    card && onTogglePin && !pinned ? (
      <Tooltip>
        <TooltipTrigger
          render={
            <TreeItemAction
              data-row-pin=""
              data-pointer="fine"
              aria-label={`pin ${conversation.title}`}
              onClick={onTogglePin}
            >
              <Pin aria-hidden />
            </TreeItemAction>
          }
        />
        <TooltipContent side="bottom" sideOffset={8}>
          Pin
        </TooltipContent>
      </Tooltip>
    ) : null

  const archiveLabel = archived ? 'Unarchive' : 'Archive'
  const ArchiveIcon = archived ? ArchiveRestore : Archive
  const archiveShortcut = onToggleArchive ? (
    <Tooltip>
      <TooltipTrigger
        render={
          <TreeItemAction
            data-pointer="fine"
            aria-label={`${archiveLabel.toLowerCase()} ${conversation.title}`}
            onClick={onToggleArchive}
          >
            <ArchiveIcon aria-hidden />
          </TreeItemAction>
        }
      />
      <TooltipContent side="bottom" sideOffset={8}>
        {archiveLabel}
      </TooltipContent>
    </Tooltip>
  ) : null

  const controls = (
    // biome-ignore lint/a11y/noStaticElementInteractions lint/a11y/useKeyWithClickEvents: a propagation boundary around the row's buttons and their menu, not a control; keys go on to the app's shortcuts.
    <span
      className="inline-flex items-center gap-1"
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.stopPropagation()}
    >
      {pinShortcut}
      {archiveShortcut}
      <DropdownMenu
        open={menuOpen}
        onOpenChange={(open) => {
          if (open) setMenuAt(null)
          setMenuOpen(open)
        }}
      >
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
          anchor={
            menuAt
              ? {
                  getBoundingClientRect: () =>
                    new DOMRect(menuAt.x, menuAt.y, 0, 0),
                }
              : undefined
          }
          align={menuAt ? 'start' : 'end'}
          sideOffset={menuAt ? 0 : 6}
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
                    <ChatMenuRadioItem key={project.id} value={project.id}>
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
          <ChatMenuItem disabled={!onTogglePin} onClick={() => onTogglePin?.()}>
            <PinIcon aria-hidden />
            {pinned ? 'Unpin' : 'Pin'}
          </ChatMenuItem>
          <ArrangeMenuItems
            move={reorder}
            archived={archived}
            onToggleArchive={onToggleArchive}
          />
          <DropdownMenuSeparator className="my-1.5" />
          {(!card || view.touch) && unsentText && onDiscardDraft ? (
            <ChatMenuItem
              onClick={(event) => onDiscardDraft(event.detail === 0)}
            >
              <X aria-hidden />
              Discard draft
            </ChatMenuItem>
          ) : null}
          <ChatMenuItem variant="destructive" onClick={onRemove}>
            <Trash2 aria-hidden />
            Delete
          </ChatMenuItem>
        </ChatMenuContent>
      </DropdownMenu>
    </span>
  )

  const caret = hasChildren ? (
    <Pressable
      className={uiClasses.treeItemCaret}
      data-leads={card || undefined}
      data-touch={view.touch || undefined}
      aria-expanded={!treeCollapsed}
      aria-label={treeCollapsed ? 'expand sub-agents' : 'collapse sub-agents'}
      onClick={(e) => {
        e.stopPropagation()
        onToggleTree?.()
      }}
    >
      <ChevronRight aria-hidden />
    </Pressable>
  ) : caretColumn && !card && !view.touch ? (
    <span
      aria-hidden
      // The controls need its room; what it lines up is hidden then.
      className={cn(uiClasses.treeItemCaret, 'group-hover/sidebar-row:hidden')}
      data-caret-placeholder=""
    />
  ) : null

  return (
    <div
      className="conversation-thread"
      style={{ '--iii-ui-tree-depth': depth } as CSSProperties}
      data-depth={depth}
    >
      {reorder ? <span aria-hidden className="reorder-grip" /> : null}
      <SidebarThreadRow
        thread={thread}
        titleWriting={titleWriting}
        variant={view.variant}
        signOnly={depth > 0}
        layout={view.layout}
        touch={view.touch}
        project={project}
        underProject={view.underProject}
        providerEntryByInstanceId={view.providers}
        isActive={active}
        isPinned={pinned}
        // Filed away, or a sub-agent that is done for now: quieter than the rest.
        isSettled={archived || activity === 'inactive'}
        unsentDraft={unsentText}
        modelLabel={view.modelLabel}
        agentName={conversation.agentProfile?.name}
        statusDetail={
          activity === 'idle' || activity === 'inactive'
            ? undefined
            : activityLabel
        }
        onThreadClick={onSelect}
        onStartRename={() => setRenaming(true)}
        onUnpin={onTogglePin}
        onDiscardDraft={onDiscardDraft}
        onContextMenu={(e) => {
          e.preventDefault()
          // The keyboard's menu key has no place of its own.
          setMenuAt(
            e.clientX || e.clientY ? { x: e.clientX, y: e.clientY } : null,
          )
          setMenuOpen(true)
        }}
        onFileDropThreads={onDropFiles}
        controls={controls}
        controlsHeld={menuOpen}
        tag={
          kindTag ? (
            <span
              className="shrink-0 rounded-xs bg-surface px-1 font-mono text-meta text-ink-ghost"
              title={kindTag.title}
            >
              {kindTag.label}
            </span>
          ) : null
        }
        caret={caret}
        surfaceRef={rowRef}
        surfaceProps={{
          // The name stays `open <title>` (how people and tests find a chat);
          // what else the row says is its description, read after the name.
          'aria-busy': titleWriting || undefined,
          'aria-label': `open ${conversation.title}`,
          'aria-description':
            [
              status ? spokenRowStatus(status, activityLabel) : null,
              project && !view.underProject ? `in ${project.name}` : null,
              view.harnessName ? `on ${view.harnessName}` : null,
              unsentText ? `not sent: ${unsentText}` : null,
              handedOffFrom.length > 0
                ? `handed off from ${handedOffFrom
                    .map((id) => view.providers.get(id)?.name ?? id)
                    .join(', ')}`
                : null,
            ]
              .filter(Boolean)
              .join(', ') || undefined,
          // The title is a heading the model writes after the first ask, so
          // tests (the published quickstart) find a chat by its session id.
          'data-conversation-id': conversation.id,
          'data-menu-open': menuOpen || undefined,
          'data-pinned': pinned || undefined,
          'data-archived': archived || undefined,
          'data-depth': depth,
          'data-activity': activity,
          'data-dragging': reorder?.dragging || undefined,
          'data-drop': reorder?.dropEdge,
          draggable: !renaming && (reorder !== undefined || !touch),
          onDragStart: handleDragStart,
          // Coming in counts as moving: after it a pointer can rest, and let go.
          onDragEnter: reorder?.onDragOver,
          onDragOver: reorder?.onDragOver,
          onDrop: reorder?.onDrop,
          onDragEnd: reorder?.onDragEnd,
          onKeyDown: (e) => {
            // ⌥↑ / ⌥↓ moves the chat, as Move up / Move down in its menu do.
            if (!reorder || !e.altKey) return
            if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return
            e.preventDefault()
            const step = e.key === 'ArrowUp' ? -1 : 1
            if (step < 0 ? reorder.canMoveUp : reorder.canMoveDown) {
              reorder.onMove(step)
              // The row re-renders in its new place; keep the focus on it.
              requestAnimationFrame(() => rowRef.current?.focus())
            }
          },
        }}
      />
      {detailsUsed ? (
        <RowDetailsDialog
          open={renaming}
          conversation={conversation}
          onOpenChange={setRenaming}
          onSave={saveDetails}
          returnFocusTo={rowRef}
          projects={depth === 0 ? projects : undefined}
        />
      ) : null}
    </div>
  )
}

/** Reads the whole list only while it is in use (`ListedConversations`). */
function RowDetailsDialog(
  props: ComponentProps<typeof ConversationDetailsDialog>,
) {
  return (
    <ConversationDetailsDialog
      {...props}
      conversations={use(ListedConversations)}
    />
  )
}
