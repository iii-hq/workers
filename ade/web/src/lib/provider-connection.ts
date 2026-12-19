/**
 * How a provider is paid for, which is what a person needs to know before
 * picking a model: the same GPT-5 spends API credits through `openai` and
 * uses the ChatGPT plan through `openai-codex`.
 *
 * - `api`: an API key the router holds (`credential_env_var` declared);
 *   every request is billed to that key.
 * - `subscription`: the provider signs in with an account of its own
 *   (Claude Code, Codex, GitHub Copilot, Antigravity): it uses that plan.
 * - `local`: a model server on this machine (llama.cpp); its key is optional.
 *
 * The router's provider list decides; the known ids below answer while the
 * list is still loading or the provider is missing from it (a restart).
 */
import type { ProviderListEntry } from '@/lib/models-catalog'

export type ConnectionKind = 'api' | 'subscription' | 'local'

const SUBSCRIPTION_IDS: ReadonlySet<string> = new Set([
  'claude-code',
  'openai-codex',
  'github-copilot',
  'antigravity',
])

const LOCAL_IDS: ReadonlySet<string> = new Set(['llamacpp', 'ollama'])

export function connectionKindOf(
  providerId: string | null | undefined,
  entry?: Pick<ProviderListEntry, 'credential_env_var'> | null,
  /** The account it signed in with, when that says how it pays
   *  (Antigravity can run on a Gemini API key instead of a Google plan). */
  account?: { kind?: ConnectionKind } | null,
): ConnectionKind {
  if (account?.kind) return account.kind
  if (!providerId) return 'api'
  if (LOCAL_IDS.has(providerId)) return 'local'
  if (SUBSCRIPTION_IDS.has(providerId)) return 'subscription'
  // A provider that declares no key env var signs in on its own.
  if (entry && entry.credential_env_var === undefined) return 'subscription'
  return 'api'
}

/** The short label: what the row's icon says when hovered or read aloud. */
export const CONNECTION_LABEL: Record<ConnectionKind, string> = {
  api: 'API key',
  subscription: 'Subscription',
  local: 'Local',
}

/** What it costs, in a sentence, for tooltips and details rows. */
export const CONNECTION_DESCRIPTION: Record<ConnectionKind, string> = {
  api: 'Billed per request to your API key',
  subscription: 'Uses your plan, no API key',
  local: 'Runs on this machine',
}
