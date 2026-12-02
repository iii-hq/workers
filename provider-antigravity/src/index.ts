#!/usr/bin/env node
import { registerWorker } from 'iii-sdk'
import { createAntigravity } from './antigravity.ts'
import { watchConfig } from './configuration.ts'
import { AntigravityProvider } from './provider.ts'
import { registerUi } from './ui.ts'

const url = process.env.III_URL ?? process.env.III_ENGINE_URL ?? 'ws://127.0.0.1:49134'
const iii = registerWorker(url, { workerName: 'provider-antigravity' })

const settings = { agy_bin: '' }
const provider = new AntigravityProvider(iii, createAntigravity({ bin: () => settings.agy_bin }))
let registered = false
// Before register(), so the first model listing already uses the saved agy path.
await watchConfig(iii, (value) => {
  if (value.agy_bin === settings.agy_bin) return
  settings.agy_bin = value.agy_bin
  console.log(`provider-antigravity: agy path set to ${value.agy_bin || 'auto'}`)
  if (registered) void provider.refresh()
})
registerUi(iii)
provider.register()
registered = true
console.log(`provider-antigravity connected to ${url}`)

let shuttingDown = false
const shutdown = async () => {
  if (shuttingDown) return
  shuttingDown = true
  // Under compose's 10s stop budget, then SIGKILL of the whole process group.
  const watchdog = setTimeout(() => process.exit(1), 8_000)
  watchdog.unref()
  try {
    await provider.close()
    await iii.shutdown()
  } finally {
    clearTimeout(watchdog)
    process.exit(0)
  }
}
process.on('SIGINT', shutdown)
process.on('SIGTERM', shutdown)
