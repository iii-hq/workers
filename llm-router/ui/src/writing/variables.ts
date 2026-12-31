/** The engine replaces `${NAME}` in every setting with that environment variable, in a template too. */

/** The engine's own pattern. A name can be nearly anything: `customer.name` and `ticket id` are ones too. */
const REFERENCE = /\$\{([^}:]+)(?::([^}]*))?\}/g

/** The variables without a default that a text names, each once. */
export function variablesIn(text: string): string[] {
  const names = [...text.matchAll(REFERENCE)].flatMap(([, name, fallback]) => (fallback === undefined ? [name] : []))
  return [...new Set(names)]
}

/** The same text, with every such name kept as it is written: its default is itself. */
export function keepAsText(text: string): string {
  return text.replace(REFERENCE, (whole, name, fallback) =>
    fallback === undefined ? `\${${name}:\${${name}}}` : whole,
  )
}
