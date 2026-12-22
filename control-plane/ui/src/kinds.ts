import { Bot, Box, Clock, Container, Cpu, GitCommitHorizontal, Globe, MessageSquare, Plug, Server, SquareTerminal, Ticket, Workflow } from '@iii-workers/icons'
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
