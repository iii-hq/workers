/**
 * Entry for the acp-client worker's injected console UI, compiled by esbuild
 * (react + @iii-dev/console-ui external) into dist/page.js and served over an
 * `ade::ui::asset` script observer (see src/ui.rs); ./styles.css ships as
 * its own `style` asset, acp-client/styles.css.
 *
 * It registers the Chat cards for the tool calls the worker's agents make
 * (`agent::execute`, `agent::plan`, `agent::edit`, …) and for their
 * sub-agents (`agent::subagent`), whose card opens the sub-agent's session
 * on a console that can.
 */

import type { Host } from '@iii-dev/console-ui'
import { createAgentCallRenderer } from './src/renderer'

export default function setup(host: Host) {
  const chat = host.chat
  const open = chat?.openConversation ? (sessionId: string) => chat.openConversation?.(sessionId) : undefined
  return host.functionCalls.register(createAgentCallRenderer(open))
}
