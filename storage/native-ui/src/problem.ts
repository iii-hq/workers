/** A failure of the worker in words for a person, and what to do about it. */
import type { Failure } from './api'

export type Remedy = 'again' | 'edit' | 'buckets'

export interface Problem {
  title: string
  words: string
  remedies: readonly Remedy[]
}

const OFFLINE = ['not_connected', 'connection_lost', 'timeout']

/** A bucket or a folder of it that can't be read. */
export function problemOf(f: Failure, bucket: string): Problem {
  switch (f.code) {
    case 'UNKNOWN_BUCKET':
      return {
        title: 'Bucket not found',
        words: `There’s no bucket “${bucket}” on this engine any more: it was deleted or renamed.`,
        remedies: ['buckets'],
      }
    case 'BUCKET_UNAVAILABLE':
      return {
        title:
          {
            secrets: 'The bucket’s secrets didn’t resolve',
            auth: 'The provider refused the bucket’s credentials',
            config: 'The bucket’s settings aren’t valid',
          }[f.stage ?? ''] ?? 'Bucket unavailable',
        words: f.message,
        remedies: ['edit', 'again'],
      }
    case 'PROVIDER_AUTH_FAILED':
      return { title: 'The provider refused the bucket’s credentials', words: f.message, remedies: ['edit', 'again'] }
    case 'OBJECT_NOT_FOUND':
      return {
        title: 'The bucket isn’t there',
        words: `“${bucket}” doesn’t exist on the provider, or the bucket’s credentials can’t see it.`,
        remedies: ['edit', 'again'],
      }
  }
  if (OFFLINE.includes(f.code)) {
    return { title: 'Engine unreachable', words: 'It loads once the engine answers again.', remedies: ['again'] }
  }
  return { title: 'Couldn’t read this folder', words: f.message, remedies: ['again'] }
}

/** Why something the person asked for didn't happen: one line for a toast. */
export function sayOf(f: Failure): string {
  if (f.code === 'OBJECT_EXISTS') return 'There’s already a file with that name.'
  if (f.code === 'BUCKET_READ_ONLY') return 'This bucket is read-only.'
  if (f.code === 'OBJECT_NOT_FOUND') return 'The file isn’t there any more.'
  if (OFFLINE.includes(f.code)) return 'The engine isn’t answering.'
  return f.message
}
