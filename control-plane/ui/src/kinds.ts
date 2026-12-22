import { Bot, Box, CircleStop, Clock, Container, Cpu, GitCommitHorizontal, Globe, MessageSquare, Pause, Play, Plug, Plus, RotateCcw, Server, SquareTerminal, Ticket, Workflow } from '@iii-workers/icons'
import type { RowKind } from './model-work'

/** The icon that says what a piece of work is: its name is the text beside it. */
export const KIND_ICON: Record<RowKind, typeof Bot> = {
  agent: Bot,
  subagent: Bot,
  workflow: Workflow,
  step: GitCommitHorizontal,
  shell: SquareTerminal,
  devserver: SquareTerminal,
  browser: Globe,
  schedule: Clock,
  worker: Server,
  ticket: Ticket,
  terminal: Bot,
  message: MessageSquare,
  outsideport: Plug,
  outsideproc: Cpu,
  container: Container,
  other: Box,
}

/** The icon of an action, in its button and in the question before it. */
export const ACTION_ICON: Record<string, typeof Play> = { run: Play, pause: Pause, resume: Play, stop: CircleStop, close: CircleStop, restart: RotateCcw, adopt: Plus }
