/** The engine replaces `${NAME}` in every setting with that environment variable, in a template too. */

/** `${NAME:${NAME}}` is the literal text `${NAME}`: its default is itself. */
const KEPT_OR_NAMED = /\$\{([A-Za-z_]\w*):\$\{\1\}\}|\$\{([A-Za-z_]\w*)\}/g

/** The variables without a default that a text names, each once. */
export function variablesIn(text: string): string[] {
  const names = [...text.matchAll(KEPT_OR_NAMED)].flatMap(([, , named]) => named ?? [])
  return [...new Set(names)]
}

/** The same text, with every such name kept as it is written. */
export function keepAsText(text: string): string {
  return text.replace(KEPT_OR_NAMED, (whole, _kept, named) => (named ? `\${${named}:\${${named}}}` : whole))
}
