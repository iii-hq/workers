/**
 * Entry for the sandbox-code-runner worker's injected console UI — compiled
 * by esbuild (react + @iii-dev/console-ui external) into dist/page.js and
 * served through an observer of `ade::ui::asset` with `kind: 'script'`
 * (see src/ui.rs). The stylesheet is its own asset: ./styles.css ships with
 * `kind: 'style'` as sandbox-code-runner/styles.css — the console mounts and
 * link-swaps it,
 * styles-before-scripts on boot.
 *
 * The worker's console contributions:
 *
 * - src/function-call-message/ — the per-op cards (run, register_function,
 *   teardown)
 * - src/sandbox-family/           — the sandbox::* daemon family cards
 *   (formerly first-party in the console)
 * - src/page/                     — the sandbox fleet page (page `sandbox`)
 *   and the session chip
 * - src/lib/shared.tsx            — the frame the op cards share
 *
 * Registrations go through `host` so the loader disposes them on hot reload /
 * worker disconnect. The chat slot is feature-detected: older consoles
 * without session chips still load everything else.
 */

import type { Host } from '@iii-dev/console-ui'
import { createSandboxCodeRunnerRenderers } from './src/function-call-message'
import { createSandboxSessionChip, SandboxPage } from './src/page'
import { registerSandboxPalette } from './src/page/palette'
import { bindSandboxHost } from './src/lib/selection'
import { createSandboxFamilyRenderer } from './src/sandbox-family'

export default function setup(host: Host) {
  bindSandboxHost(host)
  registerSandboxPalette(host)

  const removers = [
    ...createSandboxCodeRunnerRenderers(host).map((renderer) =>
      host.functionCalls.register(renderer),
    ),
    host.functionCalls.register(createSandboxFamilyRenderer(host)),
    host.pages.register({
      id: 'sandbox',
      resumable: true,
      title: 'sandbox',
      configurationId: 'sandbox-code-runner',
      render: (props) => <SandboxPage host={host} {...props} />,
    }),
    host.chat?.registerSessionChip(createSandboxSessionChip(host)),
  ].filter((remove) => remove !== undefined)

  // The loader already disposes every registration; returning the removers
  // makes an early teardown (hot reload mid-session) explicit and ordered.
  return () => {
    for (const remove of removers) remove()
  }
}
