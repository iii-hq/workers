/**
 * What one SQL statement does, in words for a row: the kind of statement and
 * the table it names. Only what is certain from the text, for every database;
 * anything else returns null and the row just says that SQL ran. Values never
 * leave this file.
 */

import type { ActionForms } from '@iii-dev/console-ui/row-words'
import { type SqlToken, tokenizeSql } from '../lib/sql'

export interface StatementWords {
  forms: ActionForms
  /** The thing at the end of the sentence; `rows` is how many it changed, when that is known. */
  thing(rows?: number): string
  /** What is gone afterwards, for the person who approves it. */
  deletes?: string
}

export const ADD: ActionForms = ['add', 'adding', 'added']
export const DELETE: ActionForms = ['delete', 'deleting', 'deleted']
export const CHANGE: ActionForms = ['change', 'changing', 'changed']
export const CREATE: ActionForms = ['create', 'creating', 'created']
export const READ_FROM: ActionForms = ['read from', 'reading from', 'read from']
const WRITE: ActionForms = ['write', 'writing', 'wrote']

const OBJECTS = new Set(['table', 'view', 'index', 'schema', 'database', 'trigger', 'sequence'])
const CREATE_WORDS = new Set(['or', 'replace', 'temp', 'temporary', 'unlogged', 'unique', 'materialized', 'virtual'])
const INSERT_WORDS = new Set(['or', 'ignore', 'replace', 'abort', 'fail', 'rollback', 'low_priority', 'high_priority'])
/** What may follow the one table of a plain read. */
const AFTER_TABLE = new Set(['where', 'group', 'having', 'order', 'limit', 'offset', 'fetch', 'for', 'window'])
/** Functions that only compute. Any other one in a SELECT could change something. */
const PURE = new Set(
  `count sum min max avg total coalesce nullif ifnull lower upper length trim substr substring round abs
  date datetime strftime now date_trunc`.split(/\s+/),
)

export function rowsOf(count: number | undefined): string {
  if (count === undefined) return 'rows'
  return count === 0 ? 'no rows' : `${count.toLocaleString('en-US')} row${count === 1 ? '' : 's'}`
}

/** `complete`: the text is all there, not still being written, so a missing WHERE is really missing. */
export function describeStatement(sql: string, complete = true): StatementWords | null {
  // Databases disagree on what a backslash does to a string, so where it ends is a guess.
  if (sql.includes('\\')) return null
  const all = tokenizeSql(sql)
  // They also disagree on comments: MySQL runs `/*! … */` and starts one at `#`, Postgres nests them.
  // MySQL wants a space after `--`, Postgres also ends that comment at a
  // carriage return, and `$$` opens a string for one and is a name for the other.
  const unclear = ({ kind, text }: SqlToken) =>
    kind === 'text' ||
    /^\$[^$]*\$/.test(text) ||
    (kind === 'comment' && /^\/\*(?:M?!|[\s\S]*\/\*)|^--\S|\r/.test(text))
  if (all.some(unclear)) return null
  const tokens = all.filter((token) => token.kind !== 'space' && token.kind !== 'comment')
  while (tokens.at(-1)?.text === ';') tokens.pop()
  if (tokens.some((token) => token.text === ';')) return null
  return new Reader(tokens, complete).read()
}

class Reader {
  private readonly depths: number[]

  constructor(
    private readonly tokens: SqlToken[],
    private readonly complete: boolean,
  ) {
    let depth = 0
    this.depths = tokens.map(({ text }) => (text === '(' ? depth++ : text === ')' ? --depth : depth))
  }

  /** The bare word at `i`, lowercased; empty for anything else. */
  private word(i: number): string {
    const token = this.tokens[i]
    return token?.kind === 'keyword' || token?.kind === 'ident' ? token.text.toLowerCase() : ''
  }

  private skip(i: number, words: ReadonlySet<string>): number {
    while (words.has(this.word(i))) i++
    return i
  }

  /** Where `word` stands outside every parenthesis, from `i` on; -1 when nowhere. */
  private outside(word: string, i = 0): number {
    return this.tokens.findIndex((_, at) => at >= i && this.depths[at] === 0 && this.word(at) === word)
  }

  /** `public.orders`, `"Order items"`: the name at `i` without its quotes, and what follows it. */
  private name(i: number): { name: string; next: number } | null {
    const parts: string[] = []
    for (;;) {
      const token = this.tokens[i]
      if (token?.kind === 'quoted') parts.push(token.text.slice(1, -1))
      else if (token?.kind === 'ident') parts.push(token.text)
      else return null
      if (this.tokens[i + 1]?.text !== '.') return { name: parts.join('.'), next: i + 1 }
      i += 2
    }
  }

  read(): StatementWords | null {
    switch (this.word(0)) {
      case 'select':
        return this.select()
      case 'insert':
      case 'replace':
        return this.insert()
      case 'update':
        return this.update()
      case 'delete':
        return this.remove()
      case 'truncate':
        return this.truncate()
      case 'create':
      case 'drop':
        return this.object(this.word(0) === 'create' ? CREATE : DELETE)
      case 'alter':
        return this.alter()
      default:
        return null
    }
  }

  private select(): StatementWords | null {
    const words = this.tokens.map((_, i) => this.word(i))
    if (words.filter((word) => word === 'select').length !== 1 || words.includes('into')) return null
    const calls = this.tokens.some(
      ({ kind }, i) => (kind === 'ident' || kind === 'quoted') && this.tokens[i + 1]?.text === '(' && !PURE.has(words[i]),
    )
    const table = calls ? null : this.name(this.outside('from') + 1 || this.tokens.length)
    if (!table) return null
    let end = table.next
    if (words[end] === 'as') end++
    if (this.tokens[end]?.kind === 'ident') end++
    // A comma, a join or a call: more than this one table.
    if (end < this.tokens.length && !AFTER_TABLE.has(words[end])) return null
    return { forms: READ_FROM, thing: () => table.name }
  }

  private insert(): StatementWords {
    const into = this.skip(1, INSERT_WORDS)
    const table = this.word(into) === 'into' ? this.name(into + 1) : null
    const to = table ? ` to ${table.name}` : ''
    // It may replace rows that are there, and MySQL then counts each twice.
    const replaces =
      this.word(0) === 'replace' ||
      this.tokens.slice(1, into).some((_, i) => this.word(i + 1) === 'replace') ||
      this.tokens.some((_, i) => this.word(i) === 'on' && ['conflict', 'duplicate'].includes(this.word(i + 1)))
    return replaces
      ? { forms: WRITE, thing: () => `rows${to}` }
      : { forms: ADD, thing: (rows) => `${rowsOf(rows)}${to}` }
  }

  /** `all rows` when nothing narrows the statement down, which is worth a warning. */
  private reach(table: string | undefined, narrowing: string[]): (rows?: number) => string {
    const everything = this.complete && table !== undefined && narrowing.every((word) => this.outside(word) < 0)
    return (rows) => (rows === undefined && everything ? 'all rows' : rowsOf(rows))
  }

  private update(): StatementWords {
    let at = this.skip(1, new Set(['low_priority', 'ignore', 'only']))
    if (this.word(at) === 'or') at += 2
    let table = this.name(at)
    if (table) {
      let end = table.next
      if (this.word(end) === 'as') end++
      if (this.word(end) !== 'set') end++
      // Anything else before SET is a join.
      if (this.word(end) !== 'set') table = null
    }
    const reach = this.reach(table?.name, ['where', 'limit', 'from'])
    return { forms: CHANGE, thing: (rows) => `${reach(rows)}${table ? ` in ${table.name}` : ''}` }
  }

  private remove(): StatementWords {
    const from = this.skip(1, new Set(['low_priority', 'quick', 'ignore']))
    const found = this.word(from) === 'from' ? this.name(this.skip(from + 1, new Set(['only']))) : null
    const table = found && this.tokens[found.next]?.text !== ',' ? found.name : undefined
    const reach = this.reach(table, ['where', 'limit', 'using'])
    const thing = (rows?: number) => `${reach(rows)}${table ? ` from ${table}` : ''}`
    return { forms: DELETE, thing, deletes: thing() }
  }

  /** A comma outside every parenthesis: more than the one name. */
  private lists(): boolean {
    return this.tokens.some(({ text }, i) => text === ',' && this.depths[i] === 0)
  }

  /** CASCADE takes more with it than the statement names. */
  private andMore(): string {
    return this.outside('cascade') < 0 ? '' : ' and what depends on it'
  }

  private truncate(): StatementWords {
    const table = this.name(this.skip(1, new Set(['table', 'only'])))
    const thing = `all rows from ${!table || this.lists() ? 'several tables' : table.name}${this.andMore()}`
    return { forms: DELETE, thing: () => thing, deletes: thing }
  }

  /** `CREATE TABLE orders`, `DROP INDEX IF EXISTS by_day`. */
  private object(forms: ActionForms): StatementWords | null {
    const at = this.skip(1, CREATE_WORDS)
    const kind = this.word(at)
    if (!OBJECTS.has(kind)) return null
    // A CREATE can hold a statement that deletes, and OR REPLACE drops the old
    // table. `ON DELETE CASCADE` is only a rule.
    const words = this.tokens.map((_, i) => this.word(i))
    const deletes = words.some(
      (word, i) => word === 'truncate' || word === 'drop' || (word === 'delete' && words[i - 1] !== 'on'),
    )
    if (forms === CREATE && (deletes || (kind === 'table' && words.slice(1, at).includes('replace')))) return null
    let next = this.skip(at + 1, new Set(['concurrently']))
    const unsure = this.word(next) === 'if'
    next = this.skip(next, new Set(['if', 'not', 'exists']))
    const named = this.name(next)
    const more = forms === DELETE ? this.andMore() : ''
    if (forms === DELETE && this.lists()) {
      const several = `${kind === 'index' ? 'several indexes' : `several ${kind}s`}${more}`
      return { forms, thing: () => several, deletes: several }
    }
    const thing = `${named ? `the ${kind} ${named.name}` : `${kind === 'index' ? 'an' : 'a'} ${kind}`}${more}`
    // The answer does not say whether it was there.
    const when = !unsure ? '' : forms === DELETE ? ', if it exists' : ', if it is missing'
    return { forms, thing: () => `${thing}${when}`, ...(forms === DELETE ? { deletes: thing } : {}) }
  }

  private alter(): StatementWords | null {
    if (this.word(1) !== 'table') return null
    const table = this.name(this.skip(2, new Set(['if', 'exists', 'only'])))
    const named = table ? `the table ${table.name}` : 'a table'
    // `ALTER COLUMN a DROP NOT NULL` and its like loosen a rule, any other DROP
    // loses something: there may be a column named `identity`.
    const loosens = (i: number) =>
      this.word(i + 1) === 'constraint' ||
      (['alter', 'column'].includes(this.word(i - 2)) &&
        ['not', 'default', 'identity', 'expression'].includes(this.word(i + 1)))
    const outside = this.tokens.map((_, i) => (this.depths[i] === 0 ? this.word(i) : ''))
    // Not the rule `ON DELETE CASCADE` of a reference that is added.
    const more = outside.some((word, i) => word === 'cascade' && outside[i - 2] !== 'on') ? ' and what depends on it' : ''
    const drops = outside.some(
      (word, i) => ['truncate', 'discard'].includes(word) || (word === 'drop' && (more !== '' || !loosens(i))),
    )
    return drops
      ? { forms: CHANGE, thing: () => `${named}, deleting parts of it${more}`, deletes: `parts of ${named}${more}` }
      : { forms: CHANGE, thing: () => named }
  }
}
