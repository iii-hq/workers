import { registerWorker } from 'iii-sdk'
import pg from 'pg'

const database = new pg.Pool({ connectionString: process.env.DATABASE_URL })
const users = () => database.query('select count(*) from users')
await users()
const iii = registerWorker(process.env.III_URL, { workerName: 'api' })
iii.registerFunction('demo::health', async () => {
  const { rows } = await users()
  return { status_code: 200, body: { users: rows[0].count } }
})
iii.observe({ function_id: 'http::on-request', args: { method: 'GET', path: '/health' } }, 'demo::health')
