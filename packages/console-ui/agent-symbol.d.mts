import type { ForwardRefExoticComponent, RefAttributes, SVGProps } from 'react'

/** The marks: the nine harness icon tokens plus the two bundled orchestration profiles. */
export type AgentSymbolKey =
  | 'agent'
  | 'code'
  | 'search'
  | 'terminal'
  | 'database'
  | 'test'
  | 'review'
  | 'docs'
  | 'design'
  | 'deepwork'
  | 'workflow'

/** One filled path of a mark, with its fill rule when it has one. */
export interface AgentSymbolPath {
  d: string
  fillRule?: 'evenodd' | 'nonzero'
}

/** Shape data per mark: the Iconly Bold icon for each token, and its frame. */
export declare const AGENT_SYMBOL_MARKS: Readonly<
  Record<AgentSymbolKey, { viewBox?: string; transform?: string; paths: readonly AgentSymbolPath[] }>
>

/** Path data per mark (the `d` strings of AGENT_SYMBOL_MARKS). */
export declare const AGENT_SYMBOL_PATHS: Readonly<Record<AgentSymbolKey, readonly string[]>>

/** The tokens a profile may pick (`icon:` frontmatter), in picker order, with labels. */
export declare const AGENT_SYMBOL_OPTIONS: ReadonlyArray<{ token: AgentSymbolKey; label: string }>

/** Which mark a profile shows: its token, else deepwork/workflow by id, else `agent`. */
export declare function agentSymbolKey(icon?: string | null, profileId?: string | null): AgentSymbolKey

export interface AgentSymbolProps extends Omit<SVGProps<SVGSVGElement>, 'ref'> {
  /** The profile's `icon` token; unknown or missing → `agent`. */
  icon?: string | null
  /** The profile id: `deepwork` and `workflow` carry their own marks. */
  profileId?: string | null
  /** Rendered width and height (default 24). */
  size?: number | string
  /** Accepted for a Lucide-shaped API and ignored: the marks are filled. */
  strokeWidth?: number | string
}

/** One filled mark with a Lucide-shaped API (`size`, `className`, `color`, aria props). */
export declare const AgentSymbol: ForwardRefExoticComponent<AgentSymbolProps & RefAttributes<SVGSVGElement>>
