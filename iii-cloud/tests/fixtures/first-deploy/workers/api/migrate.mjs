import pg from 'pg'
const db = new pg.Client({ connectionString: process.env.DATABASE_URL })
await db.connect()
await db.query('CREATE TABLE IF NOT EXISTS users (id bigint PRIMARY KEY)')
await db.end()
