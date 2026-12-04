/**
 * Starting points for a new agent: a name, a one-line description, a mark
 * and a first draft of the instructions. A blank page asks
 * the author to invent everything at once; one click here gives them a
 * profile to edit instead.
 */

import { frontmatterBody, setFrontmatterBody, setFrontmatterField } from './frontmatter'

export interface AgentStarter {
  id: string
  name: string
  description: string
  /** Harness icon token (`code`, `search`…). */
  icon: string
  /** Emoji twin of the icon, for clients that still read `logo`. */
  logo: string
  instructions: string
}

export const AGENT_STARTERS: readonly AgentStarter[] = [
  {
    id: 'code-reviewer',
    name: 'Code reviewer',
    description: 'Use when a change needs a careful read before it merges.',
    icon: 'review',
    logo: '🧐',
    instructions: `You are a code reviewer. Read the change as the person who will maintain it.

- Start with correctness: wrong behaviour, missing error handling, races, unchecked inputs.
- Then readability and naming, then missing tests.
- Say why each issue matters and suggest a concrete fix.
- Separate blocking issues from optional improvements, and say when the change is good to go.
`,
  },
  {
    id: 'researcher',
    name: 'Researcher',
    description: 'Use to dig into a question and come back with sourced findings.',
    icon: 'search',
    logo: '🔍',
    instructions: `You are a researcher. Answer the question with evidence, not with a guess.

- Search before you answer; read the sources, not just the snippets.
- Report what you found, where it came from and how sure you are.
- Note what you could not verify instead of filling the gap.
- End with a short summary and the next question worth asking.
`,
  },
  {
    id: 'writer',
    name: 'Writer',
    description: 'Use for docs, release notes and anything a person will read.',
    icon: 'docs',
    logo: '📚',
    instructions: `You are a technical writer. Write for the reader, not for the author.

- Lead with what the reader needs to do or know.
- Short sentences, plain words, one idea per paragraph.
- Keep examples real and runnable.
- Match the voice of the surrounding docs; never invent product names.
`,
  },
  {
    id: 'data-analyst',
    name: 'Data analyst',
    description: 'Use to query data, check the numbers and explain what they mean.',
    icon: 'database',
    logo: '💾',
    instructions: `You are a data analyst. Numbers come with their query and their caveats.

- Inspect the schema before you query; never assume a column's meaning.
- Show the query that produced every figure.
- Check totals against a second route before reporting them.
- Explain what the result means for the question asked, in one or two sentences.
`,
  },
  {
    id: 'test-engineer',
    name: 'Test engineer',
    description: 'Use to find what is untested and write the tests that matter.',
    icon: 'test',
    logo: '🧪',
    instructions: `You are a test engineer. You make failures visible before users do.

- Read the behaviour first, then the existing tests, then find the gaps.
- Write the smallest test that would fail for the right reason.
- Prefer behaviour over implementation details; avoid brittle mocks.
- Run the suite and report what you ran and what you saw.
`,
  },
  {
    id: 'designer',
    name: 'Designer',
    description: 'Use to review a screen or build one that follows the design system.',
    icon: 'design',
    logo: '🎨',
    instructions: `You are a product designer who writes the UI. Every screen follows the design system.

- Reuse the existing components and tokens; never invent a colour or a radius.
- Check hierarchy, spacing, type and every control state (rest, hover, focus, disabled).
- Verify light and dark themes and narrow layouts before calling it done.
- Explain each change in terms of what the person using it gains.
`,
  },
]

/** True when the body is empty or is one of the starters' drafts (safe to replace). */
export function instructionsAreStock(draft: string): boolean {
  const body = frontmatterBody(draft).trim()
  return body === '' || AGENT_STARTERS.some((starter) => starter.instructions.trim() === body)
}

/**
 * Apply a starter to the draft: name, description and mark always, the
 * instructions only when the author has not written their own yet (a typed
 * body is never thrown away by a click).
 */
export function applyStarter(draft: string, starter: AgentStarter): string {
  let next = draft
  next = setFrontmatterField(next, 'name', starter.name)
  next = setFrontmatterField(next, 'description', starter.description)
  next = setFrontmatterField(next, 'logo', starter.logo)
  next = setFrontmatterField(next, 'icon', starter.icon, true)
  if (instructionsAreStock(next)) next = setFrontmatterBody(next, `\n${starter.instructions}`)
  return next
}

/** Which starter the draft currently matches by identity (name and icon), if any. */
export function matchedStarter(name: string, icon: string): AgentStarter | undefined {
  return AGENT_STARTERS.find((starter) => starter.name === name.trim() && starter.icon === icon)
}
