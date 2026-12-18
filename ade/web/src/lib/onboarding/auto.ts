/**
 * What a first run can set up without asking anything: the providers this
 * machine is already signed in to, and a judge that needs no key of its
 * own. Kept free of I/O, like `./plan`, so the decision is tested and the
 * same list drives what the setup notice says and what it runs.
 *
 * When it finds something, setup happens on its own and the person lands in
 * the chat; the wizard is for a machine that has nothing to connect yet.
 */

import { defaultKeyInput, type KeyDetection } from '@/lib/secrets'
import { JUDGE_HUB_WORKER, JUDGE_OPTIONS, type JudgeOption } from './catalog'
import {
  activeJudge,
  connectPlan,
  type JudgeSelection,
  judgePlan,
  judgeViaReady,
  type PlanStep,
  type ProviderChoice,
  type ProviderSelection,
  type ProviderState,
  providerChoices,
  servesUsableModels,
  type ToolScan,
} from './plan'

/** The part of the wizard's machine snapshot the decision reads. */
export interface AutoSetupInputs {
  tools: readonly ToolScan[] | null
  providers: readonly ProviderState[] | null
  detections: readonly KeyDetection[] | null
  installed: ReadonlySet<string>
  /** `undefined`: the hub runs but its default could not be read. */
  judgeProvider: string | null | undefined
  judgeKeyless: ReadonlySet<string>
  envFile?: string
}

/** A coding agent found on this machine that is not signed in. */
export interface SignedOutTool {
  title: string
  /** What signs it in, as a command. */
  signIn: string
  /** What signing in brings, in the person's words (`your ChatGPT plan`). */
  plan: string
  /**
   * Why its sign-in does not count, when the scan says (`Codex is signed in
   * with an API key, not a ChatGPT account`); absent when it is simply
   * signed out.
   */
  note?: string
}

export interface AutoSetup {
  /** Providers that already serve models: nothing to do for them. */
  serving: ProviderChoice[]
  /** Providers connected by adding their worker, with nothing typed. */
  connect: ProviderSelection[]
  /** Installed coding agents that are signed out: said quietly, never an error. */
  signedOut: SignedOutTool[]
  /** The judge that already answers, when one does. */
  judgeAnswering: JudgeOption | null
  /** The judge to set up with nothing typed, when none answers. */
  judge: JudgeSelection | null
}

function keyFound(detection: KeyDetection | null | undefined): boolean {
  return (
    detection !== null &&
    detection !== undefined &&
    (detection.stored || detection.sources.length > 0)
  )
}

/**
 * Read the machine: what serves models, what can be connected without a
 * question, and which judge follows from it.
 *
 * Subscriptions lead. A coding agent signed in on this machine brings its
 * models by adding one worker: no key is read, copied or stored. A key found
 * on the machine is used only when no subscription gives a model, so a first
 * run never starts billing an API account the person did not pick while a
 * plan they already pay for is right there.
 */
export function readAutoSetup(inputs: AutoSetupInputs): AutoSetup {
  const tools = inputs.tools ?? []
  const providers = inputs.providers ?? []
  const detections = inputs.detections ?? []
  const choices = providerChoices({ tools, providers, detections })
  const states = new Map(providers.map((state) => [state.id, state]))
  const serves = (choice: ProviderChoice) => {
    const state = states.get(choice.providerId)
    return state !== undefined && servesUsableModels(state)
  }

  const serving = choices.filter(serves)
  const subscriptions: ProviderSelection[] = choices
    .filter(
      (choice) =>
        choice.kind === 'subscription' && choice.usable && !serves(choice),
    )
    .map((choice) => ({ choice }))
  const keyed: ProviderSelection[] =
    serving.length > 0 || subscriptions.length > 0
      ? []
      : choices
          .filter(
            (choice) =>
              choice.kind === 'key' &&
              !serves(choice) &&
              keyFound(choice.detection),
          )
          .slice(0, 1)
          .map((choice) => ({
            choice,
            key:
              choice.kind === 'key'
                ? defaultKeyInput(choice.detection)
                : undefined,
          }))
  const connect = [...subscriptions, ...keyed]

  const signedOut: SignedOutTool[] = choices.flatMap((choice) =>
    choice.kind === 'subscription' &&
    choice.tool?.installed === true &&
    !choice.usable &&
    !serves(choice)
      ? [
          {
            title: choice.title,
            signIn: choice.provider.signIn,
            plan: choice.provider.plan,
            ...(choice.tool.sign_in_note
              ? { note: choice.tool.sign_in_note }
              : {}),
          },
        ]
      : [],
  )

  // A judge that answers stays as it is. One whose default could not be
  // read is left alone too: unknown is not the same as none.
  const hubRunning = inputs.installed.has(JUDGE_HUB_WORKER)
  const active = hubRunning
    ? activeJudge(inputs.installed, inputs.judgeProvider ?? null)
    : undefined
  const judgeAnswering =
    active && !inputs.judgeKeyless.has(active.id) ? active : null
  const defaultUnknown = hubRunning && inputs.judgeProvider === undefined

  let judge: JudgeSelection | null = null
  if (!judgeAnswering && !defaultUnknown) {
    // What will serve models once `connect` has run.
    const after = [
      ...providers,
      ...connect.map(
        ({ choice }): ProviderState => ({
          id: choice.providerId,
          title: choice.title,
          configured: true,
          available: true,
          modelCount: 1,
        }),
      ),
    ]
    const through = JUDGE_OPTIONS.find((option) => judgeViaReady(option, after))
    const withKey = JUDGE_OPTIONS.find(
      (option) =>
        option.recommended === true &&
        option.envVar !== undefined &&
        keyFound(detections.find((entry) => entry.name === option.envVar)),
    )
    if (through) judge = { option: through, via: true }
    else if (withKey) {
      judge = {
        option: withKey,
        key: defaultKeyInput(
          detections.find((entry) => entry.name === withKey.envVar) ?? null,
        ),
      }
    }
  }

  return { serving, connect, signedOut, judgeAnswering, judge }
}

/** A model is, or can be, connected with nothing typed: setup needs no wizard. */
export function canAutoSetup(setup: AutoSetup): boolean {
  return setup.serving.length > 0 || setup.connect.length > 0
}

/** The engine actions that connect what `readAutoSetup` found. */
export function autoConnectPlan(
  setup: AutoSetup,
  inputs: Pick<AutoSetupInputs, 'installed' | 'envFile'>,
): PlanStep[] {
  return connectPlan(setup.connect, inputs.installed, inputs.envFile)
}

/**
 * The engine actions that leave the found judge answering. Read from the
 * machine as it is after the providers connected: the judge is set up only
 * when the sign-in it borrows really serves models by then.
 */
export function autoJudgePlan(
  setup: AutoSetup,
  inputs: Pick<
    AutoSetupInputs,
    'installed' | 'providers' | 'judgeProvider' | 'judgeKeyless'
  >,
): PlanStep[] {
  const { judge } = setup
  if (!judge) return []
  if (judge.via && !judgeViaReady(judge.option, inputs.providers)) return []
  const hubRunning = inputs.installed.has(JUDGE_HUB_WORKER)
  if (hubRunning && inputs.judgeProvider === undefined) return []
  return judgePlan([judge], inputs.installed, {
    currentDefault: inputs.judgeProvider ?? null,
  })
}

/** `a`, `a and b`, `a, b and c`. */
export function joinTitles(titles: readonly string[]): string {
  if (titles.length <= 1) return titles.join('')
  return `${titles.slice(0, -1).join(', ')} and ${titles[titles.length - 1]}`
}
