import type { SessionConfigOption } from '@agentclientprotocol/sdk'
import { refused } from './errors.ts'
import type { ModelListItem, ModelSelection } from './sdk.ts'

/** Cursor picks. A chat starts there, and runs there while Cursor's list isn't known. */
const AUTO = 'auto'
/** The names Cursor gives the effort; a model has one of them. */
const EFFORT = ['effort', 'reasoning', 'reasoning_effort']
const FAST = 'fast'
const MODEL_OPTION = 'model'

interface Choice {
  value: string
  name: string
}

interface Parameter {
  id: string
  name: string
  choices: Choice[]
  /** Its value until somebody picks one. */
  start: string
}

export interface Model {
  id: string
  aliases: string[]
  name: string
  description?: string
  parameters: Parameter[]
  variants?: Map<string, string>[]
}

/** Cursor's list as the options need it. A parameter without a value can't be sent, so it is left out. */
export function readModels(list: ModelListItem[]): Model[] {
  return list.map(({ id, displayName, description, aliases, parameters, variants }) => {
    const usual = variants?.find((variant) => variant.isDefault)?.params
    return {
      id,
      aliases: aliases ?? [],
      name: displayName || id,
      description,
      variants: variants?.map(({ params }) => new Map(params.map(({ id, value }) => [id, value]))),
      parameters: (parameters ?? [])
        .filter(({ values }) => values.length > 0)
        .map((parameter) => {
          const choices = parameter.values.map(({ value, displayName }) => ({ value, name: displayName || value }))
          // Fast costs more, so it starts off, whatever Cursor's usual choice is.
          const wanted = parameter.id === FAST ? 'false' : usual?.find((param) => param.id === parameter.id)?.value
          const start = choices.find(({ value }) => value === wanted) ?? choices[0]!
          return { id: parameter.id, name: parameter.displayName || parameter.id, choices, start: start.value }
        }),
    }
  })
}

/** Fast as the words a client knows for a switch. Any other shape of it stays the choice it is. */
function isSwitch({ id, choices }: Parameter): boolean {
  const both = ['false', 'true'].every((value) => choices.some((choice) => choice.value === value))
  return id === FAST && choices.length === 2 && both
}
const SWITCH = [
  { value: 'off', name: 'Off' },
  { value: 'on', name: 'On' },
]

// Adapted from T3 Code's withCursorOptionConflicts and settleProviderOptionConflicts.
// Copyright (c) 2026 T3 Tools Inc. MIT License, see README.md.
function settle(model: Model, values: Map<string, string>, picked: string) {
  const { variants } = model
  if (!variants?.length) return
  // A partial list rules nothing out for that parameter.
  const complete = model.parameters.filter(({ id, choices }) => {
    const listed = new Set(variants.map((row) => row.get(id)))
    return !listed.has(undefined) && choices.every(({ value }) => listed.has(value))
  })
  // Keep whole rows, so three or more choices also have to work together.
  let rows = variants
  const rank = ({ id }: Parameter) => (id === picked ? 0 : id === FAST && values.get(id) === 'false' ? 1 : 2)
  for (const parameter of complete.sort((a, b) => rank(a) - rank(b))) {
    const { id, choices } = parameter
    const from = choices.findIndex(({ value }) => value === values.get(id))
    const available = new Set(rows.map((row) => row.get(id)))
    // At equal distances, prefer the earlier choice.
    let nearest = -1
    for (const [index, choice] of choices.entries()) {
      if (!available.has(choice.value)) continue
      if (nearest < 0 || Math.abs(index - from) < Math.abs(nearest - from)) nearest = index
    }
    if (nearest < 0) continue
    const value = choices[nearest]!.value
    values.set(id, value)
    rows = rows.filter((row) => row.get(id) === value)
  }
}

/** The model of one session, with a value for each of its parameters. */
export class Selection {
  private models: Model[] = []
  private model: Model | undefined
  private values = new Map<string, string>()

  /**
   * Takes the account's list, and starts where a new chat does. Cursor takes
   * `auto` also from an account whose list doesn't name it, so it is offered
   * always: a chat never starts on a model of its own price nobody picked.
   */
  learn(models: Model[]): void {
    if (!models.length) return
    const listed = models.find(({ id, aliases }) => id === AUTO || aliases.includes(AUTO))
    const auto = listed ?? { id: AUTO, aliases: [], name: 'Auto', parameters: [] }
    this.models = listed ? models : [auto, ...models]
    this.enter(auto)
  }

  /** Every parameter is in it: Cursor takes the first value of one that is missing, which can be the dear one. */
  get sent(): ModelSelection {
    if (!this.model) return { id: AUTO }
    const params = [...this.values].map(([id, value]) => ({ id, value }))
    return { id: this.model.id, ...(params.length ? { params } : {}) }
  }

  /** ACP's options: the model, then what this model has. None while the list isn't known. */
  get options(): SessionConfigOption[] | undefined {
    const { model } = this
    if (!model) return undefined
    const effort = EFFORT.find((id) => model.parameters.some((parameter) => parameter.id === id))
    return [
      {
        id: MODEL_OPTION,
        name: 'Model',
        category: 'model',
        type: 'select',
        currentValue: model.id,
        options: this.models.map(({ id, name, description }) => ({ value: id, name, description })),
      },
      ...model.parameters.map((parameter): SessionConfigOption => {
        const { id, name, choices } = parameter
        const value = this.values.get(id)!
        const category = id === effort ? 'thought_level' : id === FAST ? 'speed' : 'model_config'
        const shown = isSwitch(parameter)
          ? { currentValue: value === 'true' ? 'on' : 'off', options: SWITCH }
          : { currentValue: value, options: choices }
        return { id, name, category, type: 'select', ...shown }
      }),
    ]
  }

  /** Sets one option; another model starts with its own values. Refuses what isn't offered. */
  set(id: string, value: unknown): void {
    if (id === MODEL_OPTION && this.model) {
      const model = this.models.find((model) => model.id === value)
      if (!model)
        throw noSuch(
          'model',
          value,
          this.models.map((model) => model.id),
        )
      if (model !== this.model) this.enter(model)
      return
    }
    const model = this.model
    const parameter = model?.parameters.find((parameter) => parameter.id === id)
    if (!model || !parameter) throw refused(`Grok Build (Cursor) has no option "${id}" for this model.`)
    const offered = (isSwitch(parameter) ? SWITCH : parameter.choices).map((choice) => choice.value)
    if (typeof value !== 'string' || !offered.includes(value)) throw noSuch(parameter.name, value, offered)
    this.values.set(id, isSwitch(parameter) ? String(value === 'on') : value)
    settle(model, this.values, id)
  }

  private enter(model: Model): void {
    this.model = model
    this.values = new Map(model.parameters.map(({ id, start }) => [id, start]))
    settle(model, this.values, FAST)
  }
}

function noSuch(name: string, value: unknown, offered: string[]) {
  return refused(`Grok Build (Cursor) has no ${name} "${value}". It offers: ${offered.join(', ')}.`)
}
