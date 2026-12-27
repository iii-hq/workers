/**
 * The programs that listen on a port of the engine's computer
 * (`shell::servers::*`, the ide worker): which chat each was started from, and
 * the person's Stop.
 */
import { getIiiClient } from '@/lib/iii-client'

export const SERVERS_LIST_FUNCTION_ID = 'shell::servers::list'
export const SERVERS_STOP_FUNCTION_ID = 'shell::servers::stop'
export const SERVERS_CHANGED_FUNCTION_ID = 'shell::servers::on-changed'
const LIST_TIMEOUT_MS = 15_000

/** One program that listens on one port. */
export interface RunningServer {
  /** Names this program and this port; a later program has another one. */
  id: string
  port: number
  /** The widest address it listens on. */
  host: string
  /** Where it may answer: a guess, nothing has asked it. */
  url: string
  /** The program, never its arguments. */
  name: string
  folder?: string
  started_at_ms?: number
  /** The chat it was started from, a sub-agent's own. */
  session_id?: string
  from?: 'agent' | 'terminal' | 'script'
  /** The background job it runs in (`shell::status`). */
  job_id?: string
  /** Its process group: a stop ends all of it. Not always known. */
  group?: string
  can_stop: boolean
  why_not?: string
  /** The ports of the others that end with it. */
  also_ends?: number[]
  /** It, or one that ends with it, wasn't started from a chat. */
  ask_first?: boolean
}

export interface ServersAnswer {
  servers: RunningServer[]
  /** False: ports can't be read there, so an empty list says nothing. */
  supported: boolean
  read_at_ms: number
  /**
   * Names the `localhost` the ports are on, to compare with another worker's:
   * another machine has another one. Absent where it isn't known.
   */
  localhost?: string
}

/**
 * The servers started from any chat; with `all` every other one too. A port
 * without a name is left out: it is another user's, and nobody can say or stop
 * what runs there.
 */
export async function listServers(all: boolean): Promise<ServersAnswer> {
  const client = await getIiiClient()
  const answer = await client.call<
    Omit<ServersAnswer, 'servers'> & {
      servers: (Omit<RunningServer, 'name'> & { name?: string })[]
    }
  >(SERVERS_LIST_FUNCTION_ID, { all }, { timeoutMs: LIST_TIMEOUT_MS })
  // No list is not an empty one.
  if (!Array.isArray(answer?.servers))
    throw new Error('the IDE worker gave no list')
  return {
    ...answer,
    servers: answer.servers.flatMap(({ name, ...server }) =>
      name ? [{ ...server, name }] : [],
    ),
  }
}

/**
 * Stop one. No error when it no longer ran, nor when it has started again
 * under another `id`: only a new list tells.
 */
export async function stopServer(id: string, asked = false): Promise<void> {
  const client = await getIiiClient()
  await client.call(SERVERS_STOP_FUNCTION_ID, asked ? { id, asked } : { id }, {
    timeoutMs: LIST_TIMEOUT_MS,
  })
}
