/**
 * What a thread row takes. From T3 Code (`SidebarThreadRowProps` of
 * apps/web/src/components/sidebar/SidebarThreadRow.tsx at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the row reads no store, so what T3 Code looks up in there
 * is a prop: the terminals, the model's name, the agent, the unsent words. The
 * list's own pin, menu, caret and drag handlers come in as nodes and
 * attributes. No props for groups, settling or jump hints.
 */
import type {
  ComponentProps,
  KeyboardEvent,
  MouseEvent,
  ReactNode,
  Ref,
} from 'react'
import type { IconProject } from '@/components/projects/ProjectIcon'
import type { ProjectColor } from '@/lib/backend/projects'
import type { SidebarRowLayout } from '@/lib/sidebar-row-layout'
import type { SidebarProviderEntry } from './SidebarProviderStack'
import type { SidebarThreadRowVariant } from './sidebarRowLines'
import type { SidebarThreadSummary } from './threadStatus'

/** Where a thread belongs: a chat project, or its folder. */
export interface SidebarRowProject {
  readonly name: string
  /** A chat project's colour; absent for a plain folder. */
  readonly color?: ProjectColor
  /** The folder the chat works in; absent when it has none. */
  readonly path?: string
  /** The chat project it is, for its icon; absent for a plain folder. */
  readonly chatProject?: IconProject
}

export interface SidebarThreadRowProps {
  thread: SidebarThreadSummary
  titleWriting?: boolean
  variant: SidebarThreadRowVariant
  layout: SidebarRowLayout
  project: SidebarRowProject | null
  /** A header over the row names the project. */
  underProject?: boolean
  providerEntryByInstanceId: ReadonlyMap<string, SidebarProviderEntry>
  /** The machine it runs on, when the list spans several. */
  environmentLabel?: string | null
  /** The thread's running terminals; nothing without any. */
  terminals?: ReactNode
  /** Its linked pull requests and issues; nothing without any. */
  pullRequestBadge?: ReactNode
  issueBadge?: ReactNode
  /** The pull requests by name, at the foot of the hover card. */
  pullRequestList?: ReactNode
  isActive?: boolean
  /** One of several picked in the list. */
  isSelected?: boolean
  isPinned?: boolean
  /** Asleep: how long it still sleeps takes the time's place, whatever it does. */
  snooze?: { readonly until?: number }
  /** It woke from a snooze and wasn't opened since. */
  hasWoken?: boolean
  /** Filed away: it steps back until it is pointed at. */
  isSettled?: boolean
  /** What waits unsent in its composer: the first words, or its files. */
  unsentDraft?: string
  onThreadClick?: (event: MouseEvent | KeyboardEvent) => void
  /** Double-click or F2. */
  onStartRename?: () => void
  onUnpin?: () => void
  /** `keyboard`: the button had the focus, and is gone with the draft. */
  onDiscardDraft?: (keyboard: boolean) => void
  onContextMenu?: (event: MouseEvent) => void
  onFileDropThreads?: (files: File[]) => void
  /** A sample row in the layout editor: no hover card, and it takes no files. */
  preview?: boolean

  /** What the hover card adds: the model, the agent, the group, the status in full. */
  modelLabel?: string | null
  agentName?: string
  groupName?: string
  statusDetail?: string
  /** The row's own buttons, shown in the time's place while it is pointed at. */
  controls?: ReactNode
  /** Their menu is open: they stay. */
  controlsHeld?: boolean
  /** No pointer to hover with: they stand beside the time, finger-sized. */
  touch?: boolean
  tag?: ReactNode
  caret?: ReactNode
  /** Its status is the sign alone: a sub-agent's row has the least room. */
  signOnly?: boolean
  /** The list's own attributes and drag handlers, on the row's surface. */
  surfaceProps?: Omit<ComponentProps<'div'>, 'className' | 'style'> & {
    [data: `data-${string}`]: string | number | boolean | undefined
  }
  surfaceRef?: Ref<HTMLDivElement>
}
