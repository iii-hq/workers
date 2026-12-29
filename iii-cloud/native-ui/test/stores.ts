/** What a store of an environment answers: its copies, its file, and a new password. */
import { at, iso, type Json, MINUTE, NOW } from './world'

export interface Stored {
  /** By store: the newest file asked for. */
  files: Record<string, Json>
  /** By store: its copies; one that isn't here has none, for none is made. */
  copies: Record<string, Json[]>
  /** How a copy goes that is asked for now. */
  copying?: string
}
export const LINK = 'https://files.example/dump.sql.gz?signature=opens-everything'
export const aFile = (state: string, more: Json = {}): Json => ({
  id: 'file-1',
  state,
  requested_at: iso(NOW - 10 * MINUTE),
  expires_at: iso(NOW + 50 * MINUTE),
  requested_by: 'Leo',
  ...more,
})
/** One a night at three, the newest first: of this night, or of `ago` nights before. */
export const nights = (gib: readonly number[], ago = 0): Json[] =>
  gib.map((g, i) => ({
    id: `copy-${i}`,
    created_at: iso(at(-ago - i, 3)),
    bytes: Math.round(g * 1024 ** 3),
    sha256: 'x',
  }))

const no = (status: number, code: string, message: string) => ({ status, body: { error: { code, message } } })
export function answerStore(of: Stored, all: Json[], method: string, id: string, what: string, body: Json) {
  const s = all.find((x) => x.id === id)
  if (!s) return no(404, 'NOT_FOUND', 'There is no such thing.')
  if (what === 'backups')
    return {
      status: 200,
      body: { enabled: !!of.copies[id], backups: of.copies[id] ?? [], message: 'Off.', fix: 'Wait.' },
    }
  if (what === 'backup')
    return of.copies[id]
      ? { status: 202, body: { id: 'copy-new', state: of.copying ?? 'running' } }
      : no(503, 'NOT_CONFIGURED', 'No copy was made.')
  if (what === 'rotate-credentials') {
    s.credentials = { ...(s.credentials as Json), rotating: true }
    s.rotation = { id: 'turn-1', state: 'delivering', credential_id: body.credential_id, overlap_until: null }
    return { status: 202, body: { id: 'turn-1' } }
  }
  if (what === 'exports' && method === 'POST') {
    of.files[id] ??= aFile('queued', { requested_by: 'Ana' })
    return { status: 202, body: of.files[id] }
  }
  const file = of.files[id]
  if (!file) return no(404, 'NOT_FOUND', 'There is no export.')
  if (what === 'exports') return { status: 200, body: file }
  if (what === `exports/${file.id}` && method === 'DELETE') {
    of.files[id] = { ...file, state: 'cancelled' }
    return { status: 200, body: of.files[id] }
  }
  if (what === `exports/${file.id}/download`)
    return file.state === 'ready'
      ? { status: 200, body: { url: LINK, expires_at: file.expires_at } }
      : no(409, 'CONFLICT', 'The export isn’t ready yet.')
  return no(404, 'NOT_FOUND', 'There is no such thing.')
}
