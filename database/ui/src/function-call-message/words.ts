/**
 * The words on the row of a `database::*` call: what was done to which table
 * of which database, in the tense of the call. Read loosely: the arguments may
 * still be streaming in, and a shape nobody knows only costs the words.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import { type ActionForms, actionTitle, type CallState, callState } from '@iii-dev/console-ui/row-words'
import { failureLine } from './failure-words'
import { asArray, asNumber, asRecord, asString, DB_PREFIX } from './parsers'
import { ADD, CHANGE, CREATE, DELETE, describeStatement, READ_FROM, rowsOf } from './sql-words'

type Words = FunctionCallRowSummary | null
type Fields = Record<string, unknown>

const CHECK: ActionForms = ['check', 'checking', 'checked']
const LIST: ActionForms = ['list', 'listing', 'listed']
const LOOK_UP: ActionForms = ['look up', 'looking up', 'looked up']
const READ: ActionForms = ['read', 'reading', 'read']
const RUN: ActionForms = ['run', 'running', 'ran']
const SAVE: ActionForms = ['save', 'saving', 'saved']

const text = (value: unknown): string | undefined => asString(value)?.replace(/\s+/g, ' ').trim() || undefined
const plural = (n: number, noun: string) => `${n} ${noun}${n === 1 ? '' : 's'}`
const UUID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i

type Target = NonNullable<FunctionCallRowSummary['link']>['to']
const page = (db: string, table?: string): Target => ({ page: 'database', context: table ? { db, table } : { db } })

/** The sentence with the database at its end, which is what a click opens. */
function inDatabase(
  state: CallState,
  forms: ActionForms,
  thing: string,
  db: string | undefined,
  word = ' in ',
): FunctionCallRowSummary {
  const title = `${actionTitle(state, forms, thing)}${db ? `${word}${db}` : ''}`
  return db && state === 'done' ? { title, link: { text: db, to: page(db) } } : { title }
}

const sqlOf = (input: Fields) => {
  const sql = asString(input.sql) ?? asString(input.query)
  return sql?.trim() ? sql : undefined
}

/** For SQL the row can't read: a warning is better than "Run SQL" when somebody has to approve it. */
const mayDelete = (sql: string) => /\b(?:delete|drop|truncate|or\s+replace)\b/i.test(sql)

/** One statement: what it did if that is certain, else only that SQL ran. */
function statementWords(state: CallState, input: Fields, affected: unknown, where = ''): Words {
  const sql = sqlOf(input)
  if (!sql) return null
  const known = describeStatement(sql, state !== 'running')
  const unknown = state === 'waiting' && mayDelete(sql) ? 'SQL that may delete data' : 'SQL'
  const thing = known ? known.thing(state === 'done' ? asNumber(affected) : undefined) : unknown
  return inDatabase(state, known?.forms ?? RUN, `${thing}${where}`, text(input.db))
}

function queryWords(state: CallState, input: Fields): Words {
  const sql = sqlOf(input)
  if (!sql) return null
  const known = describeStatement(sql, state !== 'running')
  return known
    ? inDatabase(state, known.forms, known.thing(), text(input.db))
    : inDatabase(state, ['query', 'querying', 'queried'], 'the database', text(input.db), ' ')
}

function statementsOf(value: unknown): string[] {
  let statements = value
  // The worker takes the list as JSON text too.
  if (typeof statements === 'string') {
    try {
      statements = JSON.parse(statements)
    } catch {
      return []
    }
  }
  return asArray(statements).flatMap((entry) => asString(entry) ?? sqlOf(asRecord(entry)) ?? [])
}

/** `, deleting the table old and all rows from log`: what a list of statements takes away. */
function losses(statements: string[]): string {
  const known = statements.map((sql) => describeStatement(sql))
  const gone = [...new Set(known.flatMap((words) => words?.deletes ?? []))]
  const maybe = statements.some((sql, i) => !known[i] && mayDelete(sql))
  if (gone.length === 0) return maybe ? ', which may delete data' : ''
  const more = Math.max(gone.length - 2, 0) + (maybe ? 1 : 0)
  return `, deleting ${gone.slice(0, 2).join(' and ')}${more > 0 ? ' and more' : ''}`
}

/** Several statements in one transaction. */
function batchWords(message: FunctionCallMessage, input: Fields, output: Fields): Words {
  const statements = statementsOf(input.statements)
  const [first] = statements
  if (!first) return null
  // It answers a statement that failed with a success.
  const undone = callState(message) === 'done' && output.committed === false
  const state = undone ? 'failed' : callState(message)
  const db = text(input.db)
  const words =
    statements.length === 1
      ? statementWords(state, { db, sql: first }, asRecord(asArray(output.results)[0]).affected_rows)
      : inDatabase(
          state,
          RUN,
          `${plural(statements.length, 'statement')}${state === 'waiting' ? losses(statements) : ''}`,
          db,
        )
  if (!undone || !words) return words
  const at = asNumber(output.failed_index)
  const which = at !== undefined && statements.length > 1 ? `Statement ${at + 1} of ${statements.length}: ` : ''
  return { ...words, subtitle: `${which}${failureLine(output.error) ?? UNSAID}`, failed: true }
}

/** The raw error could hold values, so the row does not fall back to it. */
const UNSAID = 'Open the call to see the error'

/** Calls about one table: `Added 1 row to orders in shop`. */
function tableWords(state: CallState, forms: ActionForms, before: string, input: Fields, output: Fields = {}): Words {
  const table = text(input.table)
  if (!table) return null
  const words = inDatabase(state, forms, `${before}${table}`, text(input.db))
  const db = text(input.db)
  const schema = text(output.schema) ?? text(input.schema)
  // The page knows a table by its full name, and only the answer has that for sure.
  const known = text(output.table)
  if (!words.link || !db || !known) return words
  return { ...words, link: { text: table, to: page(db, schema ? `${schema}.${known}` : known) } }
}

/** `Listed 12 tables in shop`; no number without an answer. */
function listed(state: CallState, rows: unknown, one: string, many: string, db?: string): FunctionCallRowSummary {
  if (state !== 'done' || !Array.isArray(rows)) return inDatabase(state, LIST, many, db)
  if (rows.length === 0) return { title: `Found no ${many}${db ? ` in ${db}` : ''}` }
  return inDatabase(state, LIST, `${rows.length} ${rows.length === 1 ? one : many}`, db)
}

function connectionWords(op: string, state: CallState, input: Fields, output: Fields): Words {
  const name = text(input.name)
  const done = state === 'done'
  if (op === 'testConnection') {
    const what = name ? `the connection ${name}` : 'a database connection'
    const words = { title: actionTitle(state, ['test', 'testing', 'tested'], what) }
    if (!done || output.ok !== false) return words
    const stage = text(output.stage)
    return { ...words, subtitle: `It does not work${stage ? `, it failed at: ${stage}` : ''}`, failed: true }
  }
  if (!name) return null
  const link = done ? { link: { text: name, to: page(name) } } : {}
  const say = (forms: ActionForms) => ({ title: actionTitle(state, forms, `the connection ${name}`) })
  if (op === 'getConnection') return { ...say(LOOK_UP), ...link }
  if (op === 'deleteConnection') {
    return done && output.deleted === false ? { title: `Found no connection ${name} to delete` } : say(DELETE)
  }
  const previous = text(input.previous_name)
  const words =
    previous && previous !== name
      ? { title: actionTitle(state, ['rename', 'renaming', 'renamed'], `the connection ${previous} to ${name}`) }
      : say(previous ? CHANGE : CREATE)
  // Saved either way, and the answer says if it can be used.
  return done && output.error
    ? { ...words, subtitle: 'It is saved, but does not work yet', failed: true }
    : { ...words, ...link }
}

function wordsFor(message: FunctionCallMessage): Words {
  const input = asRecord(unwrapEnvelope(message.input))
  const output = asRecord(unwrapEnvelope(message.output))
  const state = callState(message)
  const done = state === 'done'
  const db = text(input.db)
  const op = message.functionId.slice(DB_PREFIX.length)
  switch (op) {
    case 'query':
      return queryWords(state, input)
    case 'execute':
      return statementWords(state, input, output.affected_rows)
    // Unlike `query` it can write, so it is worded like a write.
    case 'transactionQuery':
    case 'transactionExecute':
      return statementWords(state, input, output.affected_rows, ' in a transaction')
    case 'executeBatch':
    case 'transaction':
      return batchWords(message, input, output)
    case 'prepareStatement': {
      const sql = sqlOf(input)
      if (!sql) return null
      // The call that runs it later only has its id: this is where to warn.
      const warning = state === 'waiting' && mayDelete(sql) ? ' that may delete data' : ''
      return inDatabase(state, ['prepare', 'preparing', 'prepared'], `an SQL statement${warning}`, db)
    }
    case 'runStatement':
      return { title: actionTitle(state, RUN, 'a prepared SQL statement') }
    case 'beginTransaction':
      return inDatabase(state, ['start', 'starting', 'started'], 'a transaction', db)
    case 'commitTransaction':
      return { title: actionTitle(state, SAVE, 'the changes of a transaction') }
    case 'rollbackTransaction':
      return { title: actionTitle(state, ['undo', 'undoing', 'undid'], 'the changes of a transaction') }
    case 'explain':
      return inDatabase(state, CHECK, 'how a query runs', db)
    case 'formatSql':
      return { title: actionTitle(state, ['format', 'formatting', 'formatted'], 'SQL') }
    case 'browseTable':
      return tableWords(state, READ_FROM, '', input)
    case 'insertRow':
      return tableWords(state, ADD, `${rowsOf(done ? (asNumber(output.affected_rows) ?? 1) : 1)} to `, input)
    case 'distinctValues': {
      const column = text(input.column)
      return column ? tableWords(state, READ, `the values of ${column} in `, input) : null
    }
    case 'columnStats':
      return tableWords(state, ['analyze', 'analyzing', 'analyzed'], 'the columns of ', input, output)
    case 'describeTable':
      return tableWords(state, LOOK_UP, output.kind === 'view' ? 'the view ' : 'the table ', input, output)
    case 'saveTableView':
      return tableWords(state, SAVE, 'the column layout of ', input)
    case 'getTableView':
      return tableWords(state, READ, 'the column layout of ', input)
    case 'listTables': {
      const views = asArray(output.tables).some((entry) => asRecord(entry).kind === 'view')
      return listed(state, output.tables, views ? 'view' : 'table', views ? 'tables and views' : 'tables', db)
    }
    case 'describeSchema': {
      const tables = done && Array.isArray(output.tables) ? plural(output.tables.length, 'table') : 'the tables'
      return inDatabase(state, LOOK_UP, tables, db)
    }
    case 'schemaDiagram':
      return inDatabase(state, LOOK_UP, 'how the tables connect', db)
    case 'health':
      return inDatabase(state, CHECK, db ? 'the health of' : 'the health of the database', db, ' ')
    case 'terminateQuery': {
      const what = input.cancel_only === true ? 'a running query' : 'a database session'
      return done && output.terminated === false
        ? { title: `Found no ${what.slice(2)} to end${db ? ` in ${db}` : ''}` }
        : inDatabase(state, ['end', 'ending', 'ended'], what, db)
    }
    case 'history':
      return inDatabase(state, LIST, 'recent queries', db)
    case 'listSavedQueries':
      return listed(state, output.queries, 'saved query', 'saved queries', db)
    case 'saveQuery': {
      const name = text(input.name)
      return name ? inDatabase(state, SAVE, `the query ${name}`, db) : null
    }
    case 'deleteSavedQuery': {
      const id = text(input.id)
      if (done && output.deleted === false) return { title: 'Found no saved query to delete' }
      return inDatabase(state, DELETE, id && !UUID.test(id) ? `the saved query ${id}` : 'a saved query', db)
    }
    case 'listDatabases':
      return listed(state, output.databases, 'database connection', 'database connections')
    case 'getConnection':
    case 'saveConnection':
    case 'deleteConnection':
    case 'testConnection':
      return connectionWords(op, state, input, output)
    default:
      return null
  }
}

export function databaseRowSummary(message: FunctionCallMessage): Words {
  const words = wordsFor(message)
  if (!words || words.subtitle || callState(message) !== 'failed') return words
  return { ...words, subtitle: failureLine(asRecord(message.output).error) ?? UNSAID }
}
