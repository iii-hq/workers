import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { databaseRowSummary } from './words'

const ok = (details: unknown) => ({ content: [], details })

function words(op: string, input: unknown, output: unknown = {}, extra: Partial<FunctionCallMessage> = {}) {
  return databaseRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `database::${op}`,
    input,
    output: ok(output),
    createdAt: 0,
    ...extra,
  })
}
const running = { running: true, output: undefined }
const waiting = { pendingApproval: true, output: undefined }
const failed = (body: unknown) => ({
  output: { error: { message: `handler error: ${JSON.stringify(body)}` } },
})
const shop = { text: 'shop', to: { page: 'database', context: { db: 'shop' } } }

describe('what a statement did', () => {
  it.each([
    ["INSERT INTO orders (mail) VALUES ('ann@example.com')", 1, 'Added 1 row to orders'],
    ['insert into orders select * from a join b on a.id = b.id on conflict do nothing', 2, 'Wrote rows to orders'],
    ['REPLACE INTO orders VALUES (1)', 2, 'Wrote rows to orders'],
    ['UPDATE public.orders AS o SET paid = 1 WHERE id = 7', 0, 'Changed no rows in public.orders'],
    ['update orders o join lines l on l.id = o.id set o.paid = 1', 3, 'Changed 3 rows'],
    ['DELETE FROM "Order items" WHERE id = 7;', 1200, 'Deleted 1,200 rows from Order items'],
    ['DROP TABLE IF EXISTS old', 0, 'Deleted the table old, if it exists'],
    ['CREATE UNIQUE INDEX by_day ON orders (day)', 0, 'Created the index by_day'],
    ['ALTER TABLE orders ADD COLUMN note text', 0, 'Changed the table orders'],
    ['ALTER TABLE orders DROP COLUMN note', 0, 'Changed the table orders, deleting parts of it'],
    ['delete from a; delete from b', 1, 'Ran SQL'],
    ['WITH x AS (SELECT 1) DELETE FROM orders', 1, 'Ran SQL'],
    ["CREATE USER ann PASSWORD 'hunter2'", 0, 'Ran SQL'],
    ['/*!50000 DROP TABLE a */', 0, 'Ran SQL'],
    ['DELETE FROM orders # WHERE id = 1', 1, 'Ran SQL'],
    ['DELETE FROM orders /* /* */ WHERE id = 1 */', 1, 'Ran SQL'],
  ])('%s', (sql, affected_rows, title) => {
    expect(words('execute', { sql }, { affected_rows })).toEqual({ title })
  })

  it.each([
    ["SELECT count(*) FROM orders o WHERE mail = 'ann@example.com' ORDER BY 1", 'Read from orders in shop'],
    ['select * from orders, lines', 'Queried the database shop'],
    ['select * from orders where id in (select id from lines)', 'Queried the database shop'],
    ['select pg_terminate_backend(pid) from sessions', 'Queried the database shop'],
    ["select '\\' from orders where a = '", 'Queried the database shop'],
  ])('%s', (query, title) => {
    expect(words('query', { db: 'shop', query })).toEqual({ title, link: shop })
  })
})

describe('before it runs', () => {
  it.each([
    ['DELETE FROM orders', 'Delete all rows from orders'],
    ['UPDATE orders SET paid = 0', 'Change all rows in orders'],
    ['DELETE FROM orders WHERE id = 1', 'Delete rows from orders'],
    ['TRUNCATE orders', 'Delete all rows from orders'],
    ['with x as (select 1) delete from orders', 'Run SQL that may delete data'],
  ])('%s', (sql, title) => {
    expect(words('execute', { sql }, {}, waiting)).toEqual({ title })
  })

  it.each([
    ['CREATE TABLE a AS WITH d AS (DELETE FROM orders RETURNING *) SELECT * FROM d', 'Run SQL that may delete data'],
    ['CREATE OR REPLACE TABLE orders (x int)', 'Run SQL that may delete data'],
    ['CREATE TRIGGER t AFTER INSERT ON o FOR EACH ROW DELETE FROM b', 'Run SQL that may delete data'],
    ['CREATE TABLE a (o int REFERENCES orders ON DELETE CASCADE)', 'Create the table a'],
    ['ALTER TABLE logs TRUNCATE PARTITION ALL', 'Change the table logs, deleting parts of it'],
    ['ALTER TABLE users DROP identity', 'Change the table users, deleting parts of it'],
    ['ALTER TABLE users ALTER COLUMN id DROP IDENTITY', 'Change the table users'],
    ['ALTER TABLE users DROP CONSTRAINT users_pkey', 'Change the table users'],
    [
      'ALTER TABLE users DROP CONSTRAINT users_pkey CASCADE',
      'Change the table users, deleting parts of it and what depends on it',
    ],
    ['ALTER TABLE users DROP COLUMN mail CASCADE', 'Change the table users, deleting parts of it and what depends on it'],
    [
      'ALTER TABLE lines DROP CONSTRAINT a, ADD CONSTRAINT b FOREIGN KEY (o) REFERENCES orders ON DELETE CASCADE',
      'Change the table lines',
    ],
    ['TRUNCATE users CASCADE', 'Delete all rows from users and what depends on it'],
    ['TRUNCATE a *, b', 'Delete all rows from several tables'],
    ['DROP SCHEMA public CASCADE', 'Delete the schema public and what depends on it'],
    ['ALTER TABLE a ADD b int --\r, DROP COLUMN c', 'Run SQL that may delete data'],
    ['ALTER TABLE a ADD $$ int, DROP COLUMN b, ADD c$$ int', 'Run SQL that may delete data'],
  ])('never sounds more harmless than it is: %s', (sql, title) => {
    expect(words('execute', { sql }, undefined, waiting)?.title).toBe(title)
  })

  it('warns of what it cannot read in a list, and before a statement is prepared', () => {
    const statements = ['DELETE FROM log WHERE id = 1', 'DROP OWNED BY app']
    expect(words('executeBatch', { statements }, undefined, waiting)?.title).toBe(
      'Run 2 statements, deleting rows from log and more',
    )
    expect(words('prepareStatement', { sql: 'DELETE FROM orders' }, undefined, waiting)?.title).toBe(
      'Prepare an SQL statement that may delete data',
    )
  })

  it('does not warn while the WHERE may still come', () => {
    expect(words('execute', { sql: 'DELETE FROM orders' }, {}, running)).toEqual({ title: 'Deleting rows from orders' })
  })

  it('names what a list of statements takes away', () => {
    const statements = ['INSERT INTO a VALUES (1)', { sql: 'DROP TABLE old' }, { query: 'DELETE FROM log' }]
    const title = 'Run 3 statements, deleting the table old and all rows from log in shop'
    expect(words('executeBatch', { db: 'shop', statements }, {}, waiting)).toEqual({ title })
    expect(words('executeBatch', { db: 'shop', statements: JSON.stringify(statements) }, {}, waiting)).toEqual({ title })
  })
})

describe('what went wrong', () => {
  const insert = { db: 'shop', sql: "INSERT INTO orders VALUES ('ann@example.com')" }
  const driver = (message: string) => failed({ code: 'DRIVER_ERROR', driver: 'x', inner_code: '1', message })

  it.each([
    [driver("Server error: `ERROR 23000 (1062): Duplicate entry 'ann@example.com' for key 'orders.mail''"), 'Duplicate entry •••'],
    [driver("Server error: `ERROR 42S02 (1146): Table 'shop.orders' doesn't exist'"), "Table 'shop.orders' doesn't exist"],
    [
      driver('duplicate key value violates unique constraint "by_mail"; detail: Key (mail)=(ann@example.com) already exists.'),
      'duplicate key value violates unique constraint "by_mail"',
    ],
    [driver("no such table: orders in INSERT INTO orders VALUES ('ann@example.com') at offset 12"), 'no such table: orders'],
    [driver('invalid input syntax for type integer: "ann@example.com"'), 'invalid input syntax for type integer: •••'],
    [failed({ code: 'QUERY_TIMEOUT', db: 'shop', timeout_ms: 5 }), 'It took too long'],
    [{ output: { error: { message: 'handler error: {"code":"DRIVER_ERROR","message":"ann@exa' } } }, 'Open the call to see the error'],
  ])('says why, without a value: %#', (extra, subtitle) => {
    expect(words('execute', insert, {}, extra)).toEqual({ title: 'Failed to add rows to orders in shop', subtitle })
  })

  it('a list that failed inside a success is no success', () => {
    const statements = ['INSERT INTO a VALUES (1)', 'INSERT INTO b VALUES (1)']
    const error = { code: 'DRIVER_ERROR', message: 'no such table: b' }
    expect(words('transaction', { db: 'shop', statements }, { committed: false, failed_index: 1, error })).toEqual({
      title: 'Failed to run 2 statements in shop',
      subtitle: 'Statement 2 of 2: no such table: b',
      failed: true,
    })
    expect(words('transaction', { db: 'shop', statements }, { committed: true })).toEqual({
      title: 'Ran 2 statements in shop',
      link: shop,
    })
  })

  it('declined is not failed', () => {
    const output = { error: { details: { status: 'denied', denied_by: 'user' } } }
    expect(words('execute', { sql: 'DROP TABLE old' }, {}, { output })).toEqual({ title: 'Declined to delete the table old' })
  })
})

describe('the other calls', () => {
  it('opens a table by the full name the answer gives', () => {
    expect(words('describeTable', { db: 'shop', table: 'orders' }, { table: 'orders', schema: 'public', kind: 'table' })).toEqual({
      title: 'Looked up the table orders in shop',
      link: { text: 'orders', to: { page: 'database', context: { db: 'shop', table: 'public.orders' } } },
    })
    expect(words('browseTable', { db: 'shop', table: 'orders' })).toEqual({ title: 'Read from orders in shop', link: shop })
  })

  it.each([
    ['insertRow', { table: 'orders', values: { mail: 'ann' } }, { affected_rows: 1 }, 'Added 1 row to orders'],
    ['listTables', {}, { tables: [{ kind: 'table' }, { kind: 'view' }] }, 'Listed 2 tables and views'],
    ['listDatabases', {}, { databases: [{}] }, 'Listed 1 database connection'],
    ['deleteSavedQuery', { id: 'top' }, { deleted: false }, 'Found no saved query to delete'],
    ['deleteConnection', { name: 'old' }, { deleted: false }, 'Found no connection old to delete'],
    ['terminateQuery', { id: '7', cancel_only: true }, { terminated: false }, 'Found no running query to end'],
    ['transactionExecute', { sql: 'DELETE FROM a WHERE b = 1' }, { affected_rows: 2 }, 'Deleted 2 rows from a in a transaction'],
    ['commitTransaction', { transaction_id: 'x' }, { committed: true }, 'Saved the changes of a transaction'],
  ])('%s', (op, input, output, title) => {
    expect(words(op, input, output)).toEqual({ title })
  })

  it('a connection that does not work is no success', () => {
    expect(words('testConnection', { name: 'shop' }, { ok: false, stage: 'auth', message: 'for user ann' })).toEqual({
      title: 'Tested the connection shop',
      subtitle: 'It does not work, it failed at: auth',
      failed: true,
    })
    expect(words('saveConnection', { name: 'shop' }, { saved: true, error: 'x' })).toMatchObject({
      title: 'Created the connection shop',
      failed: true,
    })
    expect(words('saveConnection', { name: 'shop', previous_name: 'old' }, { saved: true })).toEqual({
      title: 'Renamed the connection old to shop',
      link: shop,
    })
  })

  it('says nothing about what it does not know', () => {
    expect(words('on-config-change', {})).toBeNull()
    for (const input of [undefined, null, 'half {', [], { sql: 5 }]) {
      expect(words('query', input)).toBeNull()
      expect(words('executeBatch', input)).toBeNull()
    }
  })
})

it('says why the engine refused a call without what wraps it, and still no value', () => {
  const refused = (said: string) => ({
    output: { error: { message: `database::query: remote error (invocation_failed): handler error: ${said}` } },
  })
  const input = { db: 'shop', query: 'select 1' }
  expect(words('query', input, {}, refused('syntax error'))?.subtitle).toBe('syntax error')
  expect(words('query', input, {}, refused("bad value 'ann@example.com' given"))?.subtitle).toBe('bad value •••')
})

it('says why the database refused a call, as the harness passes its error on', () => {
  const refused = (said: string) =>
    words('query', { db: 'shop', query: 'select 1' }, {}, {
      output: { error: { code: 'DRIVER_ERROR', message: `database::query: ${said}` } },
    })?.subtitle
  expect(refused('no such table: orders')).toBe('no such table: orders')
  expect(refused("Server error: `ERROR 42S02 (1146): Table 'shop.orders' doesn't exist'")).toBe(
    "Table 'shop.orders' doesn't exist",
  )
  expect(refused("Server error: `ERROR 23000 (1062): Duplicate entry 'ann@example.com' for key 'orders.email''")).toBe(
    'Duplicate entry •••',
  )
})
