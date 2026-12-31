/**
 * What a model is called in a row and on the trigger.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */

import type { ConnectionKind } from '@/lib/provider-connection'
import type { ModelCapabilities } from './lib/types'

export type ModelEsque = {
  slug: string
  name: string
  shortName?: string | undefined
  subProvider?: string | undefined
  /** Who serves it, and how that is paid for. */
  provider?: string | undefined
  paidBy?: ConnectionKind | undefined
  /** Whose logo it has, where that isn't its provider's. */
  maker?: string | undefined
  /** The logo its provider's worker brings, for one this console doesn't know. */
  providerIcon?: string | undefined
  aliases?: ReadonlyArray<string> | undefined
  isDefault?: boolean | undefined
  badge?: 'new' | undefined
  isLegacy?: boolean | undefined
  isUnavailable?: boolean | undefined
  /** Stands for a choice that is no model: it takes no star. */
  isFixed?: boolean | undefined
  /** What can be chosen for it. */
  capabilities?: ModelCapabilities | undefined
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

function stripLeadingQualifier(
  value: string,
  qualifier: string | null | undefined,
): string {
  const trimmedQualifier = qualifier?.trim()
  if (!trimmedQualifier) {
    return value
  }

  const pattern = new RegExp(
    `^${escapeRegExp(trimmedQualifier)}(?:\\s*[.:/-]\\s*|\\s+)`,
    'iu',
  )
  return value.replace(pattern, '').trim() || value
}

export function getDisplayModelName(
  model: ModelEsque,
  options?: { preferShortName?: boolean },
): string {
  const name =
    options?.preferShortName && model.shortName ? model.shortName : model.name
  return stripLeadingQualifier(name, model.subProvider)
}

export function getTriggerDisplayModelName(model: ModelEsque): string {
  return getDisplayModelName(model, { preferShortName: true })
}
