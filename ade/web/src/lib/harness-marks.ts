import antigravity from '@/assets/harness-marks/antigravity.svg?raw'
import claudecode from '@/assets/harness-marks/claudecode.svg?raw'
import cline from '@/assets/harness-marks/cline.svg?raw'
import codebuddy from '@/assets/harness-marks/codebuddy.svg?raw'
import codex from '@/assets/harness-marks/codex.svg?raw'
import cursor from '@/assets/harness-marks/cursor.svg?raw'
import devin from '@/assets/harness-marks/devin.svg?raw'
import geminicli from '@/assets/harness-marks/geminicli.svg?raw'
import goose from '@/assets/harness-marks/goose.svg?raw'
import grok from '@/assets/harness-marks/grok.svg?raw'
import junie from '@/assets/harness-marks/junie.svg?raw'
import kilocode from '@/assets/harness-marks/kilocode.svg?raw'
import kimi from '@/assets/harness-marks/kimi.svg?raw'
import kiro from '@/assets/harness-marks/kiro.svg?raw'
import minimax from '@/assets/harness-marks/minimax.svg?raw'
import mistral from '@/assets/harness-marks/mistral.svg?raw'
import opencode from '@/assets/harness-marks/opencode.svg?raw'
import qoder from '@/assets/harness-marks/qoder.svg?raw'
import qwen from '@/assets/harness-marks/qwen.svg?raw'
import zhipu from '@/assets/harness-marks/zhipu.svg?raw'
import { bundledProviderMark } from '@/lib/provider-marks'

/**
 * Each harness's own logo, as its maker draws it (from the LobeHub icon set,
 * MIT). A harness id is the agent worker's: `acp-<key>` for an agent the
 * ACP client runs (`acp-client/src/builtin.rs`), or the worker's own id for
 * one that runs its harness itself (`claude-code`, `codex`, `pi`).
 *
 * `colour` marks are drawn as they are; a mono one (`fill="currentColor"`)
 * takes the text colour like a Lucide glyph.
 */
export interface HarnessLogo {
  svg: string
  colour: boolean
}

const colour = (svg: string): HarnessLogo => ({ svg, colour: true })
const mono = (svg: string): HarnessLogo => ({ svg, colour: false })

/** By agent key: the `acp-` prefix dropped, or the worker's harness id. */
const LOGOS: Record<string, HarnessLogo> = {
  claude: colour(claudecode),
  'claude-code': colour(claudecode),
  codex: colour(codex),
  cursor: mono(cursor),
  opencode: mono(opencode),
  gemini: colour(geminicli),
  devin: colour(devin),
  goose: mono(goose),
  qwen: colour(qwen),
  vibe: colour(mistral),
  kiro: colour(kiro),
  junie: colour(junie),
  antigravity: colour(antigravity),
  cline: mono(cline),
  kilo: mono(kilocode),
  qoder: colour(qoder),
  minimax: colour(minimax),
  'glm-acp': colour(zhipu),
  codebuddy: colour(codebuddy),
  grok: mono(grok),
  kimi: colour(kimi),
}

/** The agent key a harness id names (`acp-claude` → `claude`). */
export function harnessKey(harnessId: string): string {
  return harnessId.startsWith('acp-') ? harnessId.slice(4) : harnessId
}

/** The logo for a harness, or `undefined` when none ships here (the mark
 *  then falls back to the harness's initial). */
export function harnessLogo(harnessId: string): HarnessLogo | undefined {
  const key = harnessKey(harnessId)
  const own = LOGOS[key]
  if (own) return own
  // GitHub Copilot's mark ships with its provider worker.
  const provider = bundledProviderMark(
    key === 'copilot' ? 'github-copilot' : key,
  )
  return provider ? mono(provider) : undefined
}
