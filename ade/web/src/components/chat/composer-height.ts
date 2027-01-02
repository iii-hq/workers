import {
  type ComposerEditorSize,
  classifyComposerResize,
} from './composer-resize'

/**
 * Transition a composer's editor between measured pixel heights without
 * routing keystrokes through React state. Measuring briefly restores intrinsic
 * height; the visible transition stays on the same contenteditable node,
 * preserving selection, IME composition and its capped internal scroll.
 */
export function animateComposerHeight(
  frame: HTMLElement,
  editor: HTMLElement,
): () => void {
  if (
    typeof MutationObserver === 'undefined' ||
    typeof ResizeObserver === 'undefined'
  ) {
    return () => {}
  }

  let previousFrameSize: ComposerEditorSize | null = null
  let resizeFrame: number | null = null
  let instantResetFrame: number | null = null
  let pendingResize: 'content' | 'container' | null = null

  const clearInstantMode = () => {
    editor.removeAttribute('data-composer-height-mode')
    instantResetFrame = null
  }

  const resetInstantModeAfterFrame = () => {
    if (instantResetFrame !== null) {
      window.cancelAnimationFrame(instantResetFrame)
    }
    instantResetFrame = window.requestAnimationFrame(clearInstantMode)
  }

  const retargetHeight = (animate: boolean) => {
    const currentHeight = editor.getBoundingClientRect().height
    if (currentHeight <= 0) return
    const scrollTop = editor.scrollTop

    editor.dataset.composerHeightMode = 'instant'
    editor.dataset.composerHeightMeasuring = ''
    const targetHeight = editor.getBoundingClientRect().height
    if (targetHeight <= 0) {
      editor.removeAttribute('data-composer-height-measuring')
      clearInstantMode()
      return
    }

    if (!editor.hasAttribute('data-composer-height-ready')) {
      editor.style.setProperty('--composer-editor-height', `${targetHeight}px`)
      editor.dataset.composerHeightReady = ''
      editor.removeAttribute('data-composer-height-measuring')
      editor.scrollTop = scrollTop
      resetInstantModeAfterFrame()
      return
    }

    editor.style.setProperty('--composer-editor-height', `${currentHeight}px`)
    editor.removeAttribute('data-composer-height-measuring')
    // Commit the current visual height as the transition's new baseline.
    void editor.offsetHeight
    editor.scrollTop = scrollTop

    if (animate && Math.abs(targetHeight - currentHeight) > 0.5) {
      if (instantResetFrame !== null) {
        window.cancelAnimationFrame(instantResetFrame)
        instantResetFrame = null
      }
      clearInstantMode()
      editor.style.setProperty('--composer-editor-height', `${targetHeight}px`)
      return
    }

    editor.style.setProperty('--composer-editor-height', `${targetHeight}px`)
    resetInstantModeAfterFrame()
  }

  const scheduleResize = (kind: 'content' | 'container') => {
    // Direct/container manipulation wins when both happen in one frame.
    if (pendingResize !== 'container') pendingResize = kind
    if (resizeFrame !== null) return
    resizeFrame = window.requestAnimationFrame(() => {
      const nextResize = pendingResize
      pendingResize = null
      resizeFrame = null
      retargetHeight(nextResize === 'content')
    })
  }

  const initialRect = editor.getBoundingClientRect()
  if (initialRect.width > 0 && initialRect.height > 0) {
    editor.dataset.composerHeightMode = 'instant'
    editor.style.setProperty(
      '--composer-editor-height',
      `${initialRect.height}px`,
    )
    editor.dataset.composerHeightReady = ''
    resetInstantModeAfterFrame()
  }

  const mutationObserver = new MutationObserver(() => {
    scheduleResize('content')
  })
  mutationObserver.observe(editor, {
    characterData: true,
    childList: true,
    subtree: true,
  })
  // A suggestion takes its room and gives it back without a change of the text.
  const card = editor.closest('.composer-card')
  if (card) {
    mutationObserver.observe(card, {
      attributes: true,
      attributeFilter: ['data-suggestion-room'],
    })
  }

  const frameObserver = new ResizeObserver(() => {
    const rect = frame.getBoundingClientRect()
    if (rect.width <= 0 || rect.height <= 0) return
    const nextSize = { width: rect.width, height: rect.height }
    const resizeKind = classifyComposerResize(previousFrameSize, nextSize)
    previousFrameSize = nextSize
    if (
      resizeKind === 'container' ||
      (resizeKind === 'initial' &&
        !editor.hasAttribute('data-composer-height-ready'))
    ) {
      scheduleResize('container')
    }
  })
  frameObserver.observe(frame)

  return () => {
    mutationObserver.disconnect()
    frameObserver.disconnect()
    if (resizeFrame !== null) window.cancelAnimationFrame(resizeFrame)
    if (instantResetFrame !== null) {
      window.cancelAnimationFrame(instantResetFrame)
    }
    editor.removeAttribute('data-composer-height-measuring')
    editor.removeAttribute('data-composer-height-mode')
    editor.removeAttribute('data-composer-height-ready')
    editor.style.removeProperty('--composer-editor-height')
  }
}
