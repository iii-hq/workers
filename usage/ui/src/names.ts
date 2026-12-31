/** Agents, providers and models by the names the model picker has for them. */

import { shown } from './usage'

const NAMES: Readonly<Record<string, string>> = {
  'acp-codex': 'Codex',
  'acp-gemini': 'Gemini CLI',
  'acp-opencode': 'OpenCode',
  anthropic: 'Anthropic',
  antigravity: 'Antigravity',
  claude: 'Claude',
  'claude-code': 'Claude Code',
  codex: 'Codex',
  deepseek: 'DeepSeek',
  gemini: 'Gemini',
  'github-copilot': 'GitHub Copilot',
  kimi: 'Kimi',
  llamacpp: 'llama.cpp',
  openai: 'OpenAI',
  'openai-codex': 'Codex',
  openrouter: 'OpenRouter',
  xai: 'xAI',
  zai: 'Z.AI',
}

/**
 * What to call `agent` among `all` that are shown: two that have the same name,
 * as the two ways to Codex do, say their id too.
 */
export function agentName(agent: string, all: readonly string[]): string {
  const name = Object.hasOwn(NAMES, agent) ? NAMES[agent] : undefined
  if (!name) return shown(agent)
  const again = all.some((other) => other !== agent && Object.hasOwn(NAMES, other) && NAMES[other] === name)
  return again ? `${name} (${agent})` : name
}

/** `<agent>::<model>` as "Codex · gpt-5.5". */
export function modelName(key: string, all: readonly string[]): string {
  const [agent, ...model] = key.split('::')
  return model.length > 0 ? `${agentName(agent, all)} · ${shown(model.join('::'))}` : shown(key)
}
