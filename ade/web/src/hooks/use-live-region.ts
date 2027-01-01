/*
 * From T3 Code (apps/web/src/hooks/useLiveRegion.ts), adapted.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { useState } from 'react'

// NVDA reads a polite region's leftover text again when focus returns from a
// dialog, so an announcement is cleared once it has had time to be spoken.
// Clearing doesn't cut off speech that already started.
export const CLEAR_SPOKEN_AFTER_MS = 7_000

/**
 * A live region written straight to the DOM, so speaking never re-renders.
 * `attach` is the region element's ref callback; writes while no region is
 * attached are dropped.
 */
function createLiveRegion() {
  let region: HTMLElement | null = null
  let clearTimer: ReturnType<typeof setTimeout> | undefined

  const clear = () => {
    clearTimeout(clearTimer)
    if (region !== null) region.textContent = ''
  }

  const announce = (text: string) => {
    if (region === null) return
    clearTimeout(clearTimer)
    // Screen readers ignore a write that leaves the text unchanged, so a
    // repeat gets a trailing non-breaking space to count as new.
    region.textContent = region.textContent === text ? `${text}\u00A0` : text
    clearTimer = setTimeout(clear, CLEAR_SPOKEN_AFTER_MS)
  }

  const attach = (node: HTMLElement | null) => {
    region = node
  }

  return { attach, announce, clear }
}

export function useLiveRegion() {
  const [region] = useState(createLiveRegion)
  return region
}
