/** The engine replaces `${NAME}` in every setting with that environment variable, in a template too. */

/** The engine's own pattern. A name can be nearly anything: `customer.name` and `ticket id` are ones too. */
const REFERENCE = /\$\{([^}:]+)(?::([^}]*))?\}/g

/** The variables without a default that a text names, each once. */
export function variablesIn(text: string): string[] {
  const names = [...text.matchAll(REFERENCE)].flatMap(([, name, fallback]) => (fallback === undefined ? [name] : []))
  return [...new Set(names)]
}

/** A `$` for the engine: the default of `-`, which can't be the name of a variable. */
const DOLLAR = '${-:$}'

/** The same text, with every such name kept as it is written, also when that variable is set. */
export function keepAsText(text: string): string {
  return text.replace(REFERENCE, (whole, _name, fallback) =>
    fallback === undefined ? whole.replaceAll('${', `${DOLLAR}{`) : whole,
  )
}
