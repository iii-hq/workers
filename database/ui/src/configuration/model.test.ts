// biome-ignore-all lint/suspicious/noTemplateCurlyInString: these literals intentionally exercise ${VAR} configuration templates.
import { describe, expect, it } from 'vitest'
import {
  booleanLiteralForRawValue,
  DATABASE_CONFIG_FIELD_PATHS,
  databaseFocusRequest,
  databaseHandleError,
  driverOf,
  driverOfConfiguredUrl,
  isEnvironmentValue,
  isRawTypedValue,
  numberLiteralForRawValue,
  selectLiteralForRawValue,
  shouldMaskConfiguredUrl,
  shouldShowTlsForUrl,
} from './model'

describe('database configuration model', () => {
  it('tracks every persisted path from the Rust schema', () => {
    expect(DATABASE_CONFIG_FIELD_PATHS).toEqual([
      'databases.{name}.url',
      'databases.{name}.driver',
      'databases.{name}.host',
      'databases.{name}.port',
      'databases.{name}.user',
      'databases.{name}.password',
      'databases.{name}.database',
      'databases.{name}.journal',
      'databases.{name}.capture',
      'databases.{name}.tls.mode',
      'databases.{name}.tls.ca_cert',
      'databases.{name}.tls.client_cert',
      'databases.{name}.tls.client_key',
      'databases.{name}.tls.trust_native',
      'databases.{name}.ssh.host',
      'databases.{name}.ssh.port',
      'databases.{name}.ssh.user',
      'databases.{name}.ssh.password',
      'databases.{name}.ssh.private_key',
      'databases.{name}.ssh.passphrase',
      'databases.{name}.ssh.host_key',
      'databases.{name}.display.icon',
      'databases.{name}.display.color',
      'databases.{name}.folder',
      'databases.{name}.pool.max',
      'databases.{name}.pool.idle_timeout_ms',
      'databases.{name}.pool.acquire_timeout_ms',
      'history_max_entries',
      'history_max_bytes',
    ])
    // The driver is stored only by structured entries; a legacy url still infers it.
    expect(DATABASE_CONFIG_FIELD_PATHS).not.toContain('databases.{name}.handle')
  })

  it('mirrors the worker driver inference, including case-insensitive schemes', () => {
    expect(driverOf('postgres://localhost/app')).toBe('postgres')
    expect(driverOf('PostgreSQL://localhost/app')).toBe('postgres')
    expect(driverOf('MYSQL://localhost/app')).toBe('mysql')
    expect(driverOf('SQLite:./data/app.db')).toBe('sqlite')
    expect(driverOf('https://example.com')).toBe('unknown')
  })

  it('keeps URL templates visible while deriving driver context and TLS availability', () => {
    expect(isEnvironmentValue('${DATABASE_URL}')).toBe(true)
    expect(driverOfConfiguredUrl('${DATABASE_URL:postgres://db/app}')).toBe('postgres')
    expect(driverOfConfiguredUrl('${DATABASE_URL:mysql://db/app}')).toBe('mysql')
    expect(driverOfConfiguredUrl('${DATABASE_URL}')).toBe('unknown')
    expect(shouldShowTlsForUrl('${DATABASE_URL}')).toBe(true)
    expect(shouldMaskConfiguredUrl('${DATABASE_URL}')).toBe(false)
    expect(shouldMaskConfiguredUrl('postgres://user:secret@db/app')).toBe(true)
    expect(shouldMaskConfiguredUrl('postgres://user:secret@db/app?application_name=${APP_NAME}')).toBe(true)
    expect(shouldMaskConfiguredUrl('sqlite:${DATABASE_PATH}')).toBe(false)
    expect(shouldShowTlsForUrl('sqlite:./data/app.db')).toBe(false)
    expect(shouldShowTlsForUrl('sqlite:${DATABASE_PATH}')).toBe(false)
    expect(shouldShowTlsForUrl('${DATABASE_URL:sqlite:./data/app.db}')).toBe(true)
  })

  it('keeps one focus request stable while the database collection changes', () => {
    const first = databaseFocusRequest(['primary', 'analytics'], ['databases', 'analytics', 'url'])
    const same = databaseFocusRequest(['primary', 'analytics'], ['databases', 'analytics', 'url'])
    const renamed = databaseFocusRequest(['primary', 'warehouse'], ['databases', 'analytics', 'url'])

    expect(first).toEqual({
      key: first?.key,
      exactField: 'databases.analytics.url',
      databaseIndex: 1,
      databaseName: 'analytics',
    })
    expect(same?.key).toBe(first?.key)
    expect(renamed?.key).toBe(first?.key)
    expect(databaseFocusRequest(['primary'], undefined)).toBeNull()
  })

  it('validates connection-handle renames atomically', () => {
    const names = ['primary', 'analytics']

    expect(databaseHandleError('primary', names, '   ')).toBe('Enter a database handle.')
    expect(databaseHandleError('primary', names, 'analytics')).toContain('already exists')
    expect(databaseHandleError('primary', names, ' primary ')).toBeUndefined()
    expect(databaseHandleError('primary', names, 'warehouse')).toBeUndefined()
    expect(databaseHandleError('primary', names, 'constructor')).toBeUndefined()
  })

  it('preserves typed raw values and derives explicit number, boolean, and select replacements', () => {
    expect(isRawTypedValue('${POOL_MAX:24}')).toBe(true)
    expect(numberLiteralForRawValue('${POOL_MAX:24}', 10)).toBe(24)
    expect(numberLiteralForRawValue('${POOL_MAX}', 10)).toBe(10)
    expect(booleanLiteralForRawValue('${TRUST_NATIVE:false}', true)).toBe(false)
    expect(selectLiteralForRawValue('${TLS_MODE:verify-full}', ['disable', 'require', 'verify-full'], 'require')).toBe(
      'verify-full',
    )
  })
})
