import cloudflare from '../../../../judge/assets/marks/cloudflare.svg?raw'
import github from '../../../../judge/assets/marks/github.svg?raw'
import laya from '../../../../judge/assets/marks/laya.svg?raw'
import openai from '../../../../judge/assets/marks/openai.svg?raw'
import typesafe from '../../../../judge/assets/marks/typesafe.svg?raw'

/**
 * The judges' marks, the same files the judge worker's picker paints: TypeSafe's
 * figure (Jev), OpenAI's (Decisions), Cloudflare's (Clef), laya's arc, and
 * GitHub's for the open projects without a mark of their own (Decider, SemIf).
 * Keyed by the judge option id (the hub's provider name).
 */
const MARKS: Record<string, string> = {
  typesafe,
  openai,
  clef: cloudflare,
  laya,
  decider: github,
  semif: github,
}

export function judgeMark(id: string): string | undefined {
  return MARKS[id]
}
