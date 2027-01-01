import {
  Box,
  Brain,
  CircleDot,
  Clock,
  Code,
  Database,
  FileText,
  FolderKanban,
  Gauge,
  GitBranch,
  GitPullRequest,
  Globe,
  HardDrive,
  Library,
  type LucideIcon,
  MessageSquareText,
  Mic,
  Milestone,
  Monitor,
  Puzzle,
  RadioTower,
  SquareCode,
  SquareFunction,
  SquareKanban,
  SquareTerminal,
  Ticket,
  Traces,
} from '@iii-workers/icons'
import { ObserverIcon } from '@/components/ui/ObserverIcon'
import { buildViewOptions } from '@/lib/nav-options'
import { useExtPages } from '@/lib/ui-slots'
import {
  CHAT_SCREEN,
  screenForExtPage,
  type TabScreen,
} from '@/lib/workspace-tabs'

export interface ScreenOption {
  value: TabScreen
  label: string
  icon: LucideIcon
  description?: string
  keywords?: string[]
  /** The worker scope that injected the page; absent for console pages. */
  source?: string
}

interface PagePresentation {
  icon: LucideIcon
  description: string
  keywords?: string[]
}

const EXT_PAGE_PRESENTATION: Readonly<Record<string, PagePresentation>> = {
  browser: {
    icon: Globe,
    description: 'Browser sessions and automation.',
  },
  computer: {
    icon: Monitor,
    description: 'Desktop sessions and controls.',
  },
  database: {
    icon: Database,
    description: 'Database connections and queries.',
  },
  directory: {
    icon: Library,
    description: 'Agents, skills and kits.',
    keywords: [
      'agents',
      'skills',
      'kits',
      'agent profiles',
      'profiles',
      'instructions',
      'directory',
    ],
  },
  editor: {
    icon: Code,
    description: 'Files and code editing.',
  },
  cron: {
    icon: Clock,
    description: 'Scheduled jobs.',
    keywords: ['schedule', 'jobs'],
  },
  'eval-benchmarks': {
    icon: Gauge,
    description: 'Evaluation runs and benchmarks.',
  },
  ide: {
    icon: SquareCode,
    description: 'Files, editor, git and terminal.',
    keywords: ['editor', 'code', 'files', 'git'],
  },
  functions: {
    icon: SquareFunction,
    description: 'Registered runtime functions.',
  },
  github: {
    icon: GitPullRequest,
    description: 'Repositories and pull requests.',
  },
  memory: {
    icon: Brain,
    description: 'Stored agent memory.',
  },
  'kanban-board': {
    icon: SquareKanban,
    description: 'Tickets by status, assigned to agents.',
    keywords: ['board', 'tickets', 'issues', 'tasks', 'todo'],
  },
  'kanban-ticket': {
    icon: Ticket,
    description: 'One ticket, opened from the board.',
    keywords: ['issue', 'task'],
  },
  'kanban-releases': {
    icon: Milestone,
    description: 'Releases, target dates and progress.',
    keywords: ['milestones', 'versions', 'roadmap'],
  },
  'kanban-projects': {
    icon: FolderKanban,
    description: 'Projects and their tickets.',
    keywords: ['epics'],
  },
  'pdf-reader': {
    icon: FileText,
    description: 'PDF documents and pages.',
  },
  shell: {
    icon: SquareTerminal,
    description: 'Files, git, search and terminal.',
  },
  state: {
    icon: HardDrive,
    description: 'Shared runtime state.',
  },
  'control-plane': {
    icon: RadioTower,
    description: 'Project progress, runs, and what needs you.',
    keywords: ['overview', 'runs', 'approvals'],
  },
  'state-manager': {
    icon: HardDrive,
    description: 'Shared runtime state.',
  },
  observers: {
    icon: ObserverIcon,
    description: 'Observers and the functions they observe.',
  },
  voice: {
    icon: Mic,
    description: 'Dictation and voice input.',
    keywords: ['microphone', 'speech', 'dictation'],
  },
  worktree: {
    icon: GitBranch,
    description: 'Repository worktrees.',
  },
}

/**
 * Every screen a workspace tab can attach: the chat view, the first-party
 * pages, and the worker-injected pages (whose presence already tracks
 * worker connectedness through their scripts' observers). Configuration is absent by
 * design — console settings open as an overlay page, not a tab screen.
 */
export function useScreenOptions(): {
  screenOptions: ScreenOption[]
  extPageTitles: ReadonlyMap<string, string>
} {
  const extPages = useExtPages()
  const screenOptions: ScreenOption[] = [
    {
      value: CHAT_SCREEN,
      label: 'chat',
      icon: MessageSquareText,
      description: 'Conversations and functions.',
      keywords: ['assistant', 'agent'],
    },
    ...buildViewOptions().map((option): ScreenOption => {
      if (option.value === 'traces') {
        return {
          ...option,
          icon: Traces,
          description: 'Execution traces and spans.',
          keywords: ['observability', 'logs'],
        }
      }
      if (option.value === 'pull-requests') {
        return {
          ...option,
          icon: GitPullRequest,
          description: 'What is open, waits for you or can go in.',
          keywords: ['merge requests', 'reviews', 'checks', 'github', 'gitlab'],
        }
      }
      if (option.value === 'issues') {
        return {
          ...option,
          icon: CircleDot,
          description: 'Issues of every connected service.',
          keywords: ['tickets', 'bugs', 'github', 'gitlab', 'jira'],
        }
      }
      return {
        ...option,
        icon: Box,
        description: 'Connected runtime workers.',
        keywords: ['runtimes', 'services'],
      }
    }),
    ...extPages.map((page) => {
      const presentation = EXT_PAGE_PRESENTATION[page.id] ?? {
        icon: Puzzle,
        description: `From the ${page.scope} worker.`,
      }
      return {
        value: screenForExtPage(page.id),
        label: page.title,
        ...presentation,
        keywords: [page.id, page.scope, ...(presentation.keywords ?? [])],
        source: page.scope,
      }
    }),
  ]
  const extPageTitles = new Map(extPages.map((page) => [page.id, page.title]))
  return { screenOptions, extPageTitles }
}
