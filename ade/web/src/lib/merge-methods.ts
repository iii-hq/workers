// Adapted from T3 Code
// (apps/web/src/components/pullRequest/pullRequestDetail.logic.ts).
// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.

// Apart from `merge-button.ts`: the project dialog needs only these names.
const METHODS: Record<string, string> = {
  merge: 'Merge',
  squash: 'Squash and merge',
  rebase: 'Rebase and merge',
  'fast-forward': 'Fast-forward merge',
}

/** `name`: the service's own, for a way that isn't known here. */
export const methodLabel = (method: string, name?: string) =>
  METHODS[method] ?? name ?? method
