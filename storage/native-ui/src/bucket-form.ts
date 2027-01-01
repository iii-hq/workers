/** What the bucket editor edits: an entry of the worker's configuration, less its keys, as plain fields. */
import type { JsonObject } from '@iii-dev/native-ui'

export type System = 'local' | 's3' | 'r2' | 'gcs' | 'compatible'

export interface Form {
  system: System
  name: string
  /** The folder on the engine's disk, or the bucket at the provider. Empty: the same as the name. */
  bucket: string
  region: string
  endpoint: string
  account: string
  pathStyle: boolean
  create: boolean
  readOnly: boolean
}

export const SYSTEMS: readonly { id: System; title: string; words: string; icon: 'hard-drive' | 'cloud' | 'server' }[] =
  [
    { id: 'local', title: 'Local folder', words: 'On this engine’s own disk', icon: 'hard-drive' },
    { id: 's3', title: 'Amazon S3', words: 'A bucket of your AWS account', icon: 'cloud' },
    { id: 'r2', title: 'Cloudflare R2', words: 'A bucket of your Cloudflare account', icon: 'cloud' },
    { id: 'gcs', title: 'Google Cloud Storage', words: 'A bucket of your Google Cloud project', icon: 'cloud' },
    {
      id: 'compatible',
      title: 'S3-compatible',
      words: 'MinIO, Backblaze B2, Wasabi, DigitalOcean Spaces',
      icon: 'server',
    },
  ]

export const PRESETS: readonly { label: string; endpoint: string; region: string; pathStyle: boolean }[] = [
  { label: 'MinIO', endpoint: 'http://localhost:9000', region: 'us-east-1', pathStyle: true },
  {
    label: 'Backblaze B2',
    endpoint: 'https://s3.us-west-004.backblazeb2.com',
    region: 'us-west-004',
    pathStyle: false,
  },
  { label: 'Wasabi', endpoint: 'https://s3.us-east-1.wasabisys.com', region: 'us-east-1', pathStyle: false },
  { label: 'DigitalOcean Spaces', endpoint: 'https://nyc3.digitaloceanspaces.com', region: 'nyc3', pathStyle: false },
]

export const blank = (system: System, name = ''): Form => ({
  system,
  name,
  bucket: '',
  region: system === 's3' ? 'us-east-1' : '',
  endpoint: '',
  account: '',
  pathStyle: system === 'compatible',
  create: false,
  readOnly: false,
})

const text = (v: unknown) => (typeof v === 'string' ? v : '')

export function formOf(name: string, entry: JsonObject): Form {
  const provider = text(entry.provider)
  const endpoint = text(entry.endpoint_url)
  const system: System =
    provider === 's3' ? (endpoint ? 'compatible' : 's3') : provider === 'r2' || provider === 'gcs' ? provider : 'local'
  return {
    system,
    name,
    bucket: text(entry.bucket),
    region: text(entry.region),
    endpoint,
    account: text(entry.account_id),
    pathStyle: entry.force_path_style === true,
    create: false,
    readOnly: entry.read_only === true,
  }
}

/** The entry to save. What `was` has and the form doesn't show (its keys, redacted, and its look) goes back as it came. */
export function entryOf(form: Form, was: JsonObject = {}): JsonObject {
  const out: JsonObject = { ...was, provider: form.system === 'compatible' ? 's3' : form.system }
  const set = (key: string, value: string | boolean) => {
    if (value === '' || value === false) delete out[key]
    else out[key] = value
  }
  set('bucket', form.bucket.trim())
  set('read_only', form.readOnly)
  if (form.system === 's3' || form.system === 'compatible') {
    set('region', form.region.trim() || 'us-east-1')
    set('endpoint_url', form.system === 'compatible' ? form.endpoint.trim() : '')
    set('force_path_style', form.pathStyle)
  }
  if (form.system === 'r2') set('account_id', form.account.trim())
  if (form.system === 'r2' || form.system === 'gcs') set('endpoint_url', form.endpoint.trim())
  return out
}

export function wrongName(name: string): string | null {
  return /^[a-z0-9][a-z0-9_-]{0,62}$/.test(name)
    ? null
    : 'Use 1–63 lowercase letters, digits, “_” or “-”, starting with a letter or digit.'
}

/** Why it can't be saved yet; null when it can. */
export function lacks(form: Form, hasKeys: boolean): string | null {
  if (!form.name) return 'Give it a name.'
  const name = wrongName(form.name)
  if (name) return name
  if (form.system === 'compatible' && !/^https?:\/\/\S+$/.test(form.endpoint.trim()))
    return 'It needs the address of the service.'
  if (form.system === 'r2' && !form.account.trim()) return 'It needs the Cloudflare account ID.'
  if ((form.system === 'r2' || form.system === 'compatible') && !hasKeys)
    return 'It needs its keys, which this page can’t take yet.'
  return null
}
