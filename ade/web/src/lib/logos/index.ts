import type { HarnessEntry } from '@/lib/harnesses'
import { III_MARK_DOTS, III_MARK_STEMS, III_MARK_VIEWBOX } from '@/lib/iii-mark'
import { normalizeProviderIconSvg } from '@/lib/provider-icon'
import { REGISTRY_LOGOS } from './registry'
import { SERVICE_LOGOS } from './services'
import { T3_LOGOS } from './t3'
import { TRACKER_LOGOS } from './trackers'
import { BLACK_WHITE, type Logo } from './types'

export type { Logo } from './types'

/**
 * The console's one set of logos. A harness, the service behind it and its
 * models find the same entry here, so Codex looks the same in the picker, the
 * chat, the sidebar and Settings. T3 Code's logo where it has one, the ACP
 * registry's for any other agent, and the worker's for a service neither has.
 *
 * Draw one through `HarnessMark` (what runs a chat), `ModelMark` (beside a
 * model's name) or `ProviderIcon` (beside a service's name);
 * `logo-conformance.test.tsx` fails on a place with a logo of its own.
 */
export interface FoundLogo {
  /** Which logo it is: two places that show the same one agree on it. */
  name: string
  logo: Logo
}

const III: Logo = {
  viewBox: III_MARK_VIEWBOX,
  fill: BLACK_WHITE,
  paths: [...III_MARK_DOTS, ...III_MARK_STEMS].map(
    ({ x, y, width, height }) => ({
      d: `M${x} ${y}h${width}v${height}h${-width}z`,
    }),
  ),
}

const LOGOS: Record<string, Logo> = {
  ...REGISTRY_LOGOS,
  ...SERVICE_LOGOS,
  ...T3_LOGOS,
  ...TRACKER_LOGOS,
  iii: III,
}

/**
 * The logo of each id the console knows: a harness's (an ACP agent's without
 * its `acp-`, the keys of `acp-client/src/builtin.rs`), a provider's, or a
 * judge's (`judge-<id>`).
 */
const LOGO_OF: Record<string, string> = {
  iii: 'iii',
  // Harnesses, and the services that share their logo.
  claude: 'claude',
  'claude-code': 'claude',
  codex: 'openai',
  openai: 'openai',
  'openai-codex': 'openai',
  antigravity: 'antigravity',
  cursor: 'cursor',
  opencode: 'opencode',
  'opencode-go': 'opencode',
  pi: 'pi',
  kiro: 'kiro',
  // T3 Code draws Cursor's cube for Grok Build; here the two are listed
  // side by side, so Grok keeps its own mark, which is xAI's too.
  grok: 'xai',
  xai: 'xai',
  fx: 'fx',
  muse: 'muse',
  auggie: 'auggie',
  autohand: 'autohand',
  cline: 'cline',
  codebuddy: 'codebuddy-code',
  copilot: 'github-copilot-cli',
  'github-copilot': 'github-copilot-cli',
  corust: 'corust-agent',
  crow: 'crow-cli',
  devin: 'devin',
  dimcode: 'dimcode',
  dirac: 'dirac',
  droid: 'factory-droid',
  gemini: 'gemini',
  'glm-acp': 'glm-acp-agent',
  zai: 'glm-acp-agent',
  goose: 'goose',
  harn: 'harn',
  junie: 'junie',
  kilo: 'kilo',
  kimchi: 'kimchi',
  kimi: 'kimi-code',
  minimax: 'minimax-code',
  qoder: 'qoder',
  qwen: 'qwen-code',
  stakpak: 'stakpak',
  vibe: 'mistral-vibe',
  // Agents under their ACP registry ids, where the logo isn't the registry's.
  'antigravity-acp': 'antigravity',
  'claude-acp': 'claude',
  'codex-acp': 'openai',
  'grok-build': 'xai',
  'muse-code': 'muse',
  'opencode-v2': 'opencode',
  'pi-acp': 'pi',
  // Services only.
  anthropic: 'anthropic',
  openrouter: 'openrouter',
  ollama: 'ollama',
  elevenlabs: 'elevenlabs',
  deepseek: 'deepseek',
  sarvam: 'sarvam',
  'command-code': 'command-code',
  llamacpp: 'llamacpp',
  // Where code and issues are kept.
  github: 'github',
  gitlab: 'gitlab',
  jira: 'jira',
  // Judges. Decider and SemIf are open projects without a logo.
  'judge-openai': 'openai',
  'judge-typesafe': 'typesafe',
  'judge-clef': 'cloudflare',
  'judge-laya': 'laya',
  'judge-decider': 'github',
  'judge-semif': 'github',
}

/** Every id with a logo here. */
export const LOGO_IDS: readonly string[] = Object.keys(LOGO_OF)

/** Every logo, for the test page. */
export const EVERY_LOGO: readonly FoundLogo[] = Object.entries(LOGOS).map(
  ([name, logo]) => ({ name, logo }),
)

function keyOf(id: string): string {
  return id.startsWith('acp-') ? id.slice('acp-'.length) : id
}

function known(id: string | null | undefined): FoundLogo | null {
  const key = id ? keyOf(id) : ''
  if (!Object.hasOwn(LOGO_OF, key)) return null
  const name = LOGO_OF[key]
  return { name, logo: LOGOS[name] }
}

/** The logo a worker declared for itself (`icon_svg`): one colour, as a mask. */
function own(iconSvg: string | null | undefined): FoundLogo | null {
  const svg = normalizeProviderIconSvg(iconSvg)
  return svg
    ? {
        name: 'own',
        logo: { svg, fill: BLACK_WHITE },
      }
    : null
}

/** An agent under its ACP registry id, which nothing else here names. */
function registered(id: string | null | undefined): FoundLogo | null {
  const key = id ? keyOf(id) : ''
  return Object.hasOwn(REGISTRY_LOGOS, key)
    ? { name: key, logo: REGISTRY_LOGOS[key] }
    : null
}

/**
 * A service's logo (or an ACP agent's, which serves its own models), by
 * provider id; `null` when only its initial is left.
 */
export function providerLogo(
  providerId: string | null | undefined,
  iconSvg?: string | null,
): FoundLogo | null {
  return known(providerId) ?? own(iconSvg) ?? registered(providerId)
}

/**
 * A harness's logo: the one its catalogue row names (`mark`), then its id's,
 * then the one it brings itself.
 */
export function harnessLogo(
  harness: Pick<HarnessEntry, 'id' | 'mark' | 'icon_svg'>,
): FoundLogo | null {
  if (harness.id === 'iii') return known('iii')
  return (
    providerLogo(harness.mark) ?? providerLogo(harness.id, harness.icon_svg)
  )
}
