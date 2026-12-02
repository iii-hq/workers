#!/usr/bin/env node
/**
 * Stdio MCP server the agent launches for one turn. It only declares the caller's functions
 * (read from the JSON file in argv[2]) so the model calls them natively. It never runs them:
 * the agent's deny-all hook blocks every call, and the ACP client turns each blocked call
 * into a router function call that the caller executes.
 */
import { readFileSync } from 'node:fs'
import { createInterface } from 'node:readline'

const tools: unknown[] = JSON.parse(readFileSync(process.argv[2] ?? '', 'utf8'))
const send = (message: unknown) => process.stdout.write(`${JSON.stringify(message)}\n`)

createInterface({ input: process.stdin }).on('line', (line) => {
  let message: { id?: unknown; method?: unknown; params?: { protocolVersion?: unknown } }
  try {
    message = JSON.parse(line)
  } catch {
    return
  }
  if (message.id === undefined) return // notifications need no answer
  const reply = (result: unknown) => send({ jsonrpc: '2.0', id: message.id, result })
  switch (message.method) {
    case 'initialize':
      return reply({
        protocolVersion: message.params?.protocolVersion ?? '2025-06-18',
        capabilities: { tools: {} },
        serverInfo: { name: 'iii', version: '0.1.0' },
      })
    case 'tools/list':
      return reply({ tools })
    case 'tools/call':
      return reply({ isError: true, content: [{ type: 'text', text: 'This function runs on the host, not here.' }] })
    default:
      return reply({}) // ping, server/discover and the rest
  }
})
