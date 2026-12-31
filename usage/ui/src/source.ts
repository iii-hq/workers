import { agentName } from './names'
import { type Models, percent, shown } from './usage'

/** What `usage::everywhere` answers: also what was used outside iii. */
export interface Everywhere {
  sources: string[]
  source: Source | null
  models: Models | null
  models_missing?: string
}

export interface Source {
  worker: string
  title: string
  until_ms: number
  /** Any other provider is only in iii. */
  providers: string[]
  in_iii: { providers: string[]; tokens: number; of: number } | null
  fits: boolean
  iii_from: string | null
  iii_missing?: string
}

/** The worker to ask; null when there are several and none was picked. */
export function sourceOf(sources: readonly string[], picked: string | undefined): string | null {
  const found = sources.find((worker) => worker === picked)
  return found ?? (sources.length === 1 ? sources[0] : null)
}

/** Where the numbers are from, in sentences. */
export function told(source: Source, from: string): string[] {
  if (source.until_ms === 0) return [`${shown(source.title)} (${shown(source.worker)}) has no numbers yet.`]
  const until = new Date(source.until_ms).toISOString().slice(0, 16).replace('T', ' ')
  const lines = [`From ${shown(source.title)} (${shown(source.worker)}), up to ${until} UTC.`]
  if (source.iii_missing) lines.push(`What only iii counted is not in it: ${source.iii_missing}`)
  else if (!source.fits) lines.push('On some days it has less than iii counted, so something is missing in it.')
  else if (source.in_iii) {
    const { providers, tokens, of } = source.in_iii
    const whose = providers.map((name) => agentName(name, providers)).join(', ')
    lines.push(`Of ${whose}, ${percent(tokens / of)} of the tokens were in iii, on the days that both know.`)
  }
  if (source.iii_from && source.iii_from > from) {
    lines.push(`What was used only in iii is counted since ${source.iii_from}.`)
  }
  return lines
}
