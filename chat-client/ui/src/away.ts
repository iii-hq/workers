import type { Conversation, Message } from './api'

/** Whether there is a field for it: what is told over the field is told nowhere else then. */
export const canWriteIn = (c: Conversation): boolean => c.member && !c.archived && !c.blocked

/** What waits to go out of what is shown. What was refused does not wait: it says so itself. */
export const waitingIn = (messages: readonly Message[]): number =>
  messages.filter((m) => m.mine && m.sending === 'waiting').length

/** Said over the field while nothing goes out. `machine`: the page does not even reach the person's own machine. */
export function awayWords(waiting: number, machine: string | null): { headline: string; detail: string } {
  return {
    headline: machine === null ? 'No connection.' : `No connection to ${machine || 'your machine'}.`,
    detail:
      waiting === 0
        ? 'What you write waits here, and goes by itself.'
        : waiting === 1
          ? '1 waits here, and goes by itself.'
          : `${waiting} wait here, and go by themselves.`,
  }
}
