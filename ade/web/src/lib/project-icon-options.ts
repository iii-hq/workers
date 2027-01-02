/*
 * What the project icon picker offers: T3 Code's sections and emojis
 * (`projectIconOptions.ts`).
 * The symbols are this console's own set, so an icon it lacks is left out,
 * and T3's colours and translations are too. Its letters are in
 * `project-monogram.ts`.
 *
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */

import {
  Archive,
  Bell,
  Blocks,
  Bookmark,
  BookOpen,
  Bot,
  Braces,
  Brain,
  Bug,
  Calendar,
  Camera,
  ChartLine,
  ChartPie,
  CircleAlert,
  CircleCheck,
  CircleDot,
  Clock,
  Cloud,
  Code,
  Coffee,
  Compass,
  Cpu,
  Database,
  Eye,
  File,
  FileCode,
  Files,
  Flag,
  Flame,
  FlaskConical,
  Folder,
  FolderGit2,
  FolderOpen,
  Gamepad2,
  GitBranch,
  GitCommitHorizontal,
  GitMerge,
  GitPullRequest,
  Globe,
  Heart,
  Hourglass,
  House,
  type IconComponent,
  Image,
  Inbox,
  KeyRound,
  Leaf,
  ListTodo,
  Lock,
  Mail,
  MessageSquare,
  Monitor,
  Moon,
  Music,
  NotebookPen,
  Package,
  Palette,
  Paperclip,
  Pin,
  Puzzle,
  Rocket,
  Server,
  ShieldCheck,
  Smartphone,
  Sparkles,
  SquareKanban,
  Star,
  Sun,
  Target,
  Terminal,
  Timer,
  Users,
  Workflow,
  Wrench,
  Zap,
} from '@iii-workers/icons'

// Named one by one: with the whole set in here, every page would load it.
const symbols: ReadonlyMap<string, IconComponent> = new Map([
  ['square-kanban', SquareKanban],
  ['list-todo', ListTodo],
  ['calendar', Calendar],
  ['target', Target],
  ['flag', Flag],
  ['chart-line', ChartLine],
  ['chart-pie', ChartPie],
  ['users', Users],
  ['message-square', MessageSquare],
  ['mail', Mail],
  ['inbox', Inbox],
  ['code', Code],
  ['terminal', Terminal],
  ['braces', Braces],
  ['bug', Bug],
  ['git-branch', GitBranch],
  ['git-pull-request', GitPullRequest],
  ['git-merge', GitMerge],
  ['git-commit-horizontal', GitCommitHorizontal],
  ['server', Server],
  ['database', Database],
  ['cpu', Cpu],
  ['bot', Bot],
  ['sparkles', Sparkles],
  ['workflow', Workflow],
  ['blocks', Blocks],
  ['puzzle', Puzzle],
  ['folder', Folder],
  ['folder-open', FolderOpen],
  ['folder-git-2', FolderGit2],
  ['file', File],
  ['file-code', FileCode],
  ['files', Files],
  ['archive', Archive],
  ['book-open', BookOpen],
  ['notebook-pen', NotebookPen],
  ['bookmark', Bookmark],
  ['image', Image],
  ['paperclip', Paperclip],
  ['package', Package],
  ['circle-check', CircleCheck],
  ['circle-alert', CircleAlert],
  ['circle-dot', CircleDot],
  ['clock', Clock],
  ['hourglass', Hourglass],
  ['timer', Timer],
  ['eye', Eye],
  ['shield-check', ShieldCheck],
  ['lock', Lock],
  ['flame', Flame],
  ['zap', Zap],
  ['star', Star],
  ['heart', Heart],
  ['pin', Pin],
  ['bell', Bell],
  ['rocket', Rocket],
  ['wrench', Wrench],
  ['flask-conical', FlaskConical],
  ['key-round', KeyRound],
  ['palette', Palette],
  ['camera', Camera],
  ['music', Music],
  ['gamepad-2', Gamepad2],
  ['coffee', Coffee],
  ['brain', Brain],
  ['globe', Globe],
  ['cloud', Cloud],
  ['smartphone', Smartphone],
  ['monitor', Monitor],
  ['house', House],
  ['compass', Compass],
  ['leaf', Leaf],
  ['sun', Sun],
  ['moon', Moon],
])

/** The drawing of that name; none for one only a newer console offers. */
export function projectSymbol(name: string): IconComponent | undefined {
  return symbols.get(name)
}

export const PROJECT_ICON_CATEGORIES: ReadonlyArray<{
  readonly label: string
  readonly icons: ReadonlyArray<string>
}> = [
  {
    label: 'Work',
    icons: [
      'square-kanban',
      'list-todo',
      'calendar',
      'target',
      'flag',
      'chart-line',
      'chart-pie',
      'users',
      'message-square',
      'mail',
      'inbox',
    ],
  },
  {
    label: 'Code',
    icons: [
      'code',
      'terminal',
      'braces',
      'bug',
      'git-branch',
      'git-pull-request',
      'git-merge',
      'git-commit-horizontal',
      'server',
      'database',
      'cpu',
      'bot',
      'sparkles',
      'workflow',
      'blocks',
      'puzzle',
    ],
  },
  {
    label: 'Files',
    icons: [
      'folder',
      'folder-open',
      'folder-git-2',
      'file',
      'file-code',
      'files',
      'archive',
      'book-open',
      'notebook-pen',
      'bookmark',
      'image',
      'paperclip',
      'package',
    ],
  },
  {
    label: 'Status',
    icons: [
      'circle-check',
      'circle-alert',
      'circle-dot',
      'clock',
      'hourglass',
      'timer',
      'eye',
      'shield-check',
      'lock',
      'flame',
      'zap',
      'star',
      'heart',
      'pin',
      'bell',
    ],
  },
  {
    label: 'Objects',
    icons: [
      'rocket',
      'wrench',
      'flask-conical',
      'key-round',
      'palette',
      'camera',
      'music',
      'gamepad-2',
      'coffee',
      'brain',
    ],
  },
  {
    label: 'Places',
    icons: [
      'globe',
      'cloud',
      'smartphone',
      'monitor',
      'house',
      'compass',
      'leaf',
      'sun',
      'moon',
    ],
  },
]

export const PROJECT_EMOJI_CATEGORIES: ReadonlyArray<{
  readonly label: string
  readonly emojis: ReadonlyArray<{
    readonly emoji: string
    readonly label: string
  }>
}> = [
  {
    label: 'Work and tech',
    emojis: [
      { emoji: '💻', label: 'Computer' },
      { emoji: '🖥️', label: 'Desktop' },
      { emoji: '⌨️', label: 'Keyboard' },
      { emoji: '📱', label: 'Mobile' },
      { emoji: '🌐', label: 'Web' },
      { emoji: '🤖', label: 'Robot' },
      { emoji: '🧠', label: 'Brain' },
      { emoji: '⚙️', label: 'Gear' },
      { emoji: '🛠️', label: 'Tools' },
      { emoji: '🧪', label: 'Test tube' },
      { emoji: '🗄️', label: 'Database' },
      { emoji: '☁️', label: 'Cloud' },
      { emoji: '📦', label: 'Package' },
      { emoji: '🔒', label: 'Lock' },
    ],
  },
  {
    label: 'Ideas and status',
    emojis: [
      { emoji: '🚀', label: 'Rocket' },
      { emoji: '✨', label: 'Sparkles' },
      { emoji: '⚡', label: 'Lightning' },
      { emoji: '🔥', label: 'Fire' },
      { emoji: '💡', label: 'Idea' },
      { emoji: '🧩', label: 'Puzzle' },
      { emoji: '📊', label: 'Chart' },
      { emoji: '📚', label: 'Books' },
    ],
  },
  {
    label: 'Fun and life',
    emojis: [
      { emoji: '🎮', label: 'Game' },
      { emoji: '🎵', label: 'Music' },
      { emoji: '🎬', label: 'Movie' },
      { emoji: '🖼️', label: 'Picture' },
      { emoji: '🛍️', label: 'Shopping' },
      { emoji: '🦄', label: 'Unicorn' },
      { emoji: '🐙', label: 'Octopus' },
      { emoji: '🌱', label: 'Seedling' },
    ],
  },
]

export const PROJECT_EMOJIS = PROJECT_EMOJI_CATEGORIES.flatMap(
  (category) => category.emojis,
)

const CATEGORY_ICONS = PROJECT_ICON_CATEGORIES.flatMap(
  (category) => category.icons,
)

export function filterProjectIconNames(query: string): ReadonlyArray<string> {
  const filter = query.trim().toLowerCase().replaceAll(/\s+/g, '-')
  const matches = CATEGORY_ICONS.filter((name) => name.includes(filter))
  // The exact name first; the rest keep their order.
  return matches.sort((a, b) => Number(b === filter) - Number(a === filter))
}

/** `git-branch` as a person reads it: "Git Branch". */
export function iconLabel(name: string): string {
  return name
    .split('-')
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(' ')
}

export function firstEmoji(value: string): string | null {
  const trimmed = value.trim()
  if (!trimmed) return null
  const segments = new Intl.Segmenter(undefined, {
    granularity: 'grapheme',
  }).segment(trimmed)
  const segment = segments[Symbol.iterator]().next().value?.segment
  const isFlag = /^\p{Regional_Indicator}{2}$/u.test(segment ?? '')
  const isKeycap = /^[#*0-9]\uFE0F?\u20E3$/u.test(segment ?? '')
  if (
    !segment ||
    (!/\p{Extended_Pictographic}/u.test(segment) && !isFlag && !isKeycap)
  ) {
    return null
  }
  return segment
}
