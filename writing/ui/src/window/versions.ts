/** Every version of the written text. Nothing the person had on screen is ever lost. */
import type { Request } from './kinds'

export interface Version {
  text: string
  /** What it was written from. Another kind, place or note starts a new text. */
  from: Request
  /** Who wrote it, as `provider::model`. */
  model: string
}

export interface Versions {
  all: readonly Version[]
  /** The one on screen; -1 before there is any. */
  at: number
}

export const NOTHING: Versions = { all: [], at: -1 }

/** The new one goes to the end, also after Undo, so that none is dropped. */
export function written({ all }: Versions, version: Version): Versions {
  return { all: [...all, version], at: all.length }
}

/** One back or forth. */
export function step({ all, at }: Versions, by: -1 | 1): Versions {
  return { all, at: Math.min(Math.max(at + by, Math.min(0, all.length - 1)), all.length - 1) }
}

/** The person changed the text on screen. */
export function typed({ all, at }: Versions, text: string): Versions {
  return { all: all.map((version, index) => (index === at ? { ...version, text } : version)), at }
}

export function isSame(a: Request, b: Request): boolean {
  return a.kind === b.kind && a.scope === b.scope && a.note === b.note && a.answering === b.answering
}
