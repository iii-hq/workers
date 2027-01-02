/**
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import type { ProviderInstanceEntry } from '../lib/instances'

/** Why a harness can't be opened. */
export function describeUnavailableInstance(
  entry: ProviderInstanceEntry,
): string {
  const label = entry.displayName
  // An unavailable instance (a driver this build lacks or the policy leaves out) says why instead.
  if ((!entry.enabled && entry.isAvailable) || entry.status === 'disabled') {
    return `${label}: Disabled in settings.`
  }
  if (entry.status === 'ready' && entry.isAvailable) {
    return label
  }
  const message = entry.snapshot.message?.trim()
  if (message) {
    return entry.status === 'error'
      ? `${label}: Unavailable. ${message}`
      : entry.status === 'warning'
        ? `${label}: Limited. ${message}`
        : `${label}: Not ready. ${message}`
  }
  return entry.status === 'error'
    ? `${label}: Unavailable.`
    : entry.status === 'warning'
      ? `${label}: Limited.`
      : `${label}: Not ready.`
}
