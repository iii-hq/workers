/**
 * Thin READ client over the iii-directory worker for the chat:
 *
 *  - `directory::system-prompts::*` — the new-session identity picker.
 *  - `directory::skills::*` — listed by the session ID filter and offered as
 *    `/skill:<id>` slash commands (only the manual command resolves a body).
 *  - `directory::kits::list` — kit updates offered on the new-session screen.
 *
 * Neither family is authored from here. Skills are authored in the
 * iii-directory worker's own page; system prompts have no console surface at
 * all — `directory::system-prompts::create` / `update` / `delete`, or editing
 * `system-prompts/*.md` on disk, are the only ways in.
 */

import type { IiiClient } from '@/lib/iii-client'

/* These fetches sit on interactive surfaces (pickers, palette, send path);
 * a hung directory worker must fail them fast, not hold the UI to the
 * client's 5-minute default call timeout. */
const FETCH_TIMEOUT_MS = 10_000

export interface PromptEntry {
  name: string
  description: string
  modified_at: string
}

export interface PromptBody extends PromptEntry {
  body: string
}

/** Where a skill's file came from; `kit` and `worker` name their owner. */
export interface SkillSource {
  kind: 'kit' | 'worker' | 'local' | 'global' | 'builtin'
  kit?: string
  worker?: string
}

export interface SkillEntry {
  id: string
  /** The name agents call it by; absent on older Directory workers. */
  name?: string
  title: string
  description: string
  modified_at: string
  disable_model_invocation: boolean
  /** Absent on older Directory workers. */
  source?: SkillSource
  /** Words in a message that ask for it, and who chose them. Absent when it
   *  has none, and on older Directory workers. */
  phrases?: string[]
  phrases_by?: 'person' | 'skill'
}

export interface SkillBody {
  id: string
  title: string
  body: string
  disable_model_invocation: boolean
  /** Absolute on-disk path of the skill file; its parent directory is the
   * skill's base directory (where `scripts/`, `reference/` payload lives).
   * Absent on directory workers that predate the field. */
  path?: string
  modified_at: string
}

/**
 * The skill body with its base directory announced. Payload skills
 * (agent-skills convention: SKILL.md beside scripts/ and reference/)
 * reference their own files by relative path and need the runtime to say
 * where they live — without this line a session scoped to the user's
 * project can never find them. Body-only when the worker sends no path.
 */
export function skillBodyWithBaseDir(skill: SkillBody): string {
  if (!skill.path) return skill.body
  // Both separators: the worker ships Windows binaries, so `path` can be a
  // `C:\...\SKILL.md`. A missing separator must fall through to body-only —
  // `slice(0, -1)` would otherwise hand the model a path with its last
  // character shaved off, which is worse than saying nothing.
  const cut = Math.max(
    skill.path.lastIndexOf('/'),
    skill.path.lastIndexOf('\\'),
  )
  if (cut <= 0) return skill.body
  const dir = skill.path.slice(0, cut)
  return `${skill.body}\n\nSkill base directory: ${dir} — resolve the skill's relative paths (scripts/, reference/, …) against it; keep the working directory at the user's project.`
}

export async function listPrompts(client: IiiClient): Promise<PromptEntry[]> {
  const res = await client.call<{ prompts: PromptEntry[] }>(
    'directory::system-prompts::list',
    {},
    { timeoutMs: FETCH_TIMEOUT_MS },
  )
  return res.prompts
}

export async function getPrompt(
  client: IiiClient,
  name: string,
): Promise<PromptBody> {
  return client.call<PromptBody>(
    'directory::system-prompts::get',
    { name },
    { timeoutMs: FETCH_TIMEOUT_MS },
  )
}

export async function listSkills(client: IiiClient): Promise<SkillEntry[]> {
  const res = await client.call<{ skills: SkillEntry[] }>(
    'directory::skills::list',
    { include_description: true },
    { timeoutMs: FETCH_TIMEOUT_MS },
  )
  return res.skills
}

export async function getSkill(
  client: IiiClient,
  id: string,
): Promise<SkillBody> {
  return client.call<SkillBody>(
    'directory::skills::get',
    { id },
    { timeoutMs: FETCH_TIMEOUT_MS },
  )
}

/* ── agent profiles (`directory::agents::*`) — the new-session picker ── */

export interface AgentEntry {
  id: string
  name: string
  description: string
  logo: string | null
  icon: string | null
  /** Semantic display color; absent on older Directory workers. */
  color?: string | null
  model: string | null
  reasoning_effort?: string | null
  skill_count: number | null
  /** Hidden from the new-session gallery; absent on older Directory workers. */
  hidden?: boolean
  /**
   * Example request for the empty composer while this profile is selected;
   * profile-local (never inherited) and absent on older Directory workers.
   */
  composer_placeholder?: string | null
  /** Where the file came from (`kit` names the owning kit); absent on older Directory workers. */
  source?: { kind: string; kit?: string | null } | null
  modified_at: string
}

export async function listAgents(client: IiiClient): Promise<AgentEntry[]> {
  const res = await client.call<{ agents: AgentEntry[] }>(
    'directory::agents::list',
    {},
    { timeoutMs: FETCH_TIMEOUT_MS },
  )
  return res.agents
}

/** An installed kit with a newer release that is not ignored. */
export interface KitUpdateEntry {
  kit: string
  current: string
  available: string
  /** Crosses a major version: the Directory review flags it too. */
  major: boolean
}

/** Reads the Directory's own update-check cache; never asks the registry. */
export async function listKitUpdates(
  client: IiiClient,
): Promise<KitUpdateEntry[]> {
  const res = await client.call<{
    kits?: {
      kit: string
      version: string
      update?: { available?: string | null; major?: boolean } | null
    }[]
  }>('directory::kits::list', {}, { timeoutMs: FETCH_TIMEOUT_MS })
  return (res?.kits ?? []).flatMap(({ kit, version, update }) =>
    update?.available
      ? [
          {
            kit,
            current: version,
            available: update.available,
            major: update.major === true,
          },
        ]
      : [],
  )
}
