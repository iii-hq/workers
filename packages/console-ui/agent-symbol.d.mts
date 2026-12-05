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

/** Path data per mark: the Iconly "Light" icon for each token, on its 24-unit grid. */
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
  strokeWidth?: number | string
}

/** One mark with a Lucide-shaped API (`size`, `strokeWidth`, `className`, `color`, aria props). */
export declare const AgentSymbol: ForwardRefExoticComponent<AgentSymbolProps & RefAttributes<SVGSVGElement>>
