import type { IIIClient } from 'iii-sdk'

/** Compose names the entry `<namespace>-<container>` through III_CONFIG_NAME. */
export const CONFIG_ID = process.env.III_CONFIG_NAME?.trim() || 'provider-antigravity'
/** The ADE finds the injected settings form by this family, whatever the entry id. */
export const UI_FORM = 'provider-antigravity'
const CONFIG_FN_ID = 'provider-antigravity::on-config-change'
const TIMEOUT_MS = 5_000
const RETRY_MS = 1_000
const MAX_RETRY_MS = 30_000

export type Settings = { agy_bin: string }

export const SCHEMA = {
  type: 'object',
  additionalProperties: false,
  properties: {
    agy_bin: {
      type: 'string',
      maxLength: 4096,
      pattern: '^$|^/', // absolute path or empty: a relative path would depend on the worker's cwd
      default: '',
      description: 'Absolute path of the agy binary. Empty: AGY_BIN, then ~/.local/bin/agy, then agy on PATH.',
    },
  },
}

/**
 * Creates the worker's configuration entry (keeping any stored value), applies the stored settings,
 * and applies them again on every save. Failures are warned, never thrown: until the configuration
 * worker answers, the worker runs on AGY_BIN and the defaults and retries in the background.
 */
export async function watchConfig(iii: IIIClient, apply: (value: Settings) => void): Promise<void> {
  const call = (function_id: string, payload: Record<string, unknown>) =>
    iii.call({ function_id, namespace: 'default', payload, timeoutMs: TIMEOUT_MS })
  const reload = async () => {
    try {
      const response = await call('configuration::get', { id: CONFIG_ID, raw: false })
      apply(settings(response))
      return true
    } catch (error) {
      console.warn(`${CONFIG_ID}: configuration::get failed, keeping the current settings: ${errorText(error)}`)
      return false
    }
  }
  const ensure = async () => {
    try {
      await call('configuration::ensure', {
        id: CONFIG_ID,
        name: 'Antigravity',
        description: 'Antigravity CLI (agy) setup: install, sign in, models, and an optional agy path.',
        schema: SCHEMA,
        metadata: { ui_form: UI_FORM },
        initial_value: { agy_bin: '' },
      })
      return true
    } catch (error) {
      console.warn(`${CONFIG_ID}: configuration unavailable, using AGY_BIN and defaults for now: ${errorText(error)}`)
      return false
    }
  }
  // ensure keeps a stored value, so a retry is safe.
  const ready = async () => (await ensure()) && (await reload())
  if (await ready()) return watch()
  // The engine can take longer than the call timeout to accept the connection (restart, slow boot):
  // retry with backoff. index.ts applies a value that arrives after register() through provider.refresh().
  void (async () => {
    let delay = RETRY_MS
    do {
      await new Promise((resolve) => setTimeout(resolve, delay))
      delay = Math.min(delay * 2, MAX_RETRY_MS)
    } while (!(await ready()))
    console.log(`${CONFIG_ID}: configuration available`)
    watch()
  })()

  function watch() {
    iii.registerFunction(
      CONFIG_FN_ID,
      async () => {
        await reload() // the event never carries the value
        return null
      },
      {
        description: 'Internal: reload provider-antigravity settings when they change.',
        metadata: { internal: true },
        request_format: { type: 'object', properties: {} },
        response_format: { type: 'null' },
      },
    )
    iii.observe(
      {
        function_id: 'configuration::on-updated',
        filters: { 'input.id': { $eq: CONFIG_ID }, 'input.event_type': { $eq: 'configuration:updated' } },
        capture: ['output'],
      },
      CONFIG_FN_ID,
    )
  }
}

function settings(response: unknown): Settings {
  const value = (response as { value?: { agy_bin?: unknown } } | null)?.value
  return { agy_bin: typeof value?.agy_bin === 'string' ? value.agy_bin.trim() : '' }
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}
