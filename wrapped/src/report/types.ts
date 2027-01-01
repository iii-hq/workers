// After T3 Code's `wrappedReport.ts`: see NOTICE.

/** With fewer prompts than this, a year has nothing to tell. */
export const MIN_PROMPTS = 20

export type Family = 'claude' | 'gpt' | 'gemini' | 'grok' | 'other'

/** `name` is one anybody can read about: see `models.ts`. */
export interface HistoryModel {
  readonly name: string
  readonly family: Family
}

export interface Prompt {
  /** Its chat, in `threads`. */
  readonly t: number
  readonly at: number
  family: Family
  /** The model that answered it, in `models`. */
  m?: number | undefined
}

/** One year of a person's chats: only when things happened, and what they cost. */
export interface History {
  readonly threads: readonly string[]
  readonly models: readonly HistoryModel[]
  readonly prompts: Prompt[]
  /** The chats archived in the year. */
  readonly settled: number[]
  /** Chat, start and end of every stretch an agent worked, and whether it was longer before it was cut at New Year. */
  readonly turns: (readonly [number, number, number, isTooLong?: true])[]
  /** Work one agent handed to another. */
  readonly tasks: { readonly from?: number; readonly to?: number }[]
  /** USD of every answer whose price is known, and when it came. */
  readonly spend: { readonly at: number; readonly family: Family; readonly usd: number; readonly m?: number }[]
}

/** How much time one bar covers. Short histories use weeks or days. */
export type Unit = 'month' | 'week' | 'day'

export interface Trend {
  /** One bar per period, oldest first. Null when the period has too little to show. */
  readonly bars: readonly { readonly start: string; readonly value: number | null }[]
  /** Index of the highest bar with enough active days to name. */
  readonly peak: number
  /** Index of the newest bar with enough active days to name. */
  readonly latest: number
  /** Index of the oldest such bar when `latest` is far from it; null when little changed. */
  readonly changedFrom: number | null
}

/** A job title for the person's year, from what stands out most in their own numbers. */
export type Title =
  | 'airTrafficController'
  | 'middleManager'
  | 'absenteeBoss'
  | 'speedrunner'
  | 'nightShift'
  | 'openingShift'
  | 'weekendWarrior'
  | 'freeAgent'
  | 'regular'

export interface Span {
  readonly startedAt: number
  readonly endedAt: number
}

/** A person's year. A part is missing when there is too little for it. */
export interface Report {
  readonly year: number
  readonly unit: Unit
  /** The first day with a prompt; null without any. */
  readonly since: string | null
  readonly prompts: number
  readonly settledThreads: number
  /** Prompts on every active day, oldest first. */
  readonly daily: readonly { readonly day: string; readonly prompts: number }[]
  readonly families?: readonly {
    readonly start: string
    /** Shares from 0 to 1, of the families used; null when the period has too little to show. */
    readonly shares: Readonly<Partial<Record<Family, number>>> | null
  }[]
  /** The most prompted model of each day, and for how many days each one was that. */
  readonly mainModel?: {
    readonly days: readonly { readonly day: string; readonly model: string }[]
    readonly ranking: readonly { readonly model: HistoryModel; readonly days: number }[]
  }
  /** Tasks one model handed to another, most first. */
  readonly handoffs?: readonly {
    readonly from: HistoryModel
    readonly to: HistoryModel
    readonly tasks: number
  }[]
  readonly promptsPerDay?: Trend
  readonly hours?: {
    /** Prompts in each local hour, midnight first. */
    readonly prompts: readonly number[]
    readonly busiest: number
    /** The longest stretch with almost no prompts. It can wrap past midnight. */
    readonly quiet?: { readonly from: number; readonly length: number }
  }
  /** Most agents working at the same moment. */
  readonly peakAgents: number
  /** That moment, and when each of those agents started and finished. */
  readonly peak?: { readonly at: number; readonly spans: readonly Span[] }
  /** The chat with the most prompts, and how many each of its days got. */
  readonly longestThread?: {
    readonly threadId: string
    readonly prompts: number
    readonly days: readonly { readonly day: string; readonly prompts: number }[]
  }
  /** The break between two prompts in which agents worked the most, and their work inside it. */
  readonly away?: Span & {
    readonly agentHours: number
    readonly spans: readonly (Span & { readonly threadId: string })[]
  }
  /** The day agents worked the most hours between them, only when that is more than a day has. */
  readonly workday?: {
    readonly day: string
    readonly agentHours: number
    /** Longest first. */
    readonly threads: readonly { readonly threadId: string; readonly hours: number }[]
  }
  /** USD of the answers whose price is known, only from $20 on. */
  readonly spend?: {
    readonly since: string
    readonly until: string
    readonly totalUsd: number
    /** Up to 3 models, most first. */
    readonly models: readonly { readonly model: HistoryModel; readonly usd: number }[]
    /** Everything beyond them, models without a public name included. */
    readonly restUsd: number
    readonly peakDay?: { readonly day: string; readonly usd: number }
    /** Set when one family led the prompts while another took most of the money. */
    readonly contrast?: {
      readonly promptFamily: Family
      readonly spendFamily: Family
      readonly spendShare: number
    }
  }
  readonly title: Title
  /** What earned it: a count, minutes for a prompt, or a share from 0 to 1. */
  readonly titleValue: number
}

/** What `wrapped::report` answers. */
export interface Response {
  report: Report
  /** Of the chats the story points at, by id, for the person's own eyes: they are on no picture they share. */
  titles: Record<string, string>
  /** Chats that could not be read, and are not counted. */
  unread_chats: number
}
