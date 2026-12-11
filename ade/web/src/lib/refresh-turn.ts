/**
 * Every refresh button in the console and in worker pages turns its glyph
 * when pressed, without each page wiring a loading state to it.
 *
 * A press starts the turn; at the end of each revolution the glyph keeps
 * going while its button is still busy (disabled or `aria-busy`), else it
 * stops on that whole turn. Pages that already spin the glyph themselves
 * (`iii-ui-spin`, `animate-spin`) are left alone.
 */

const GLYPH = 'svg[data-iii-icon="refresh-cw"]'
const OWN_SPIN = /(^|\s)(iii-ui-spin|animate-spin)(\s|$)/

function isBusy(button: Element): boolean {
  return (
    (button instanceof HTMLButtonElement && button.disabled) ||
    button.getAttribute('aria-disabled') === 'true' ||
    button.getAttribute('aria-busy') === 'true' ||
    button.querySelector('[aria-busy="true"]') !== null
  )
}

function ownsSpin(glyph: SVGElement): boolean {
  return OWN_SPIN.test(glyph.getAttribute('class') ?? '')
}

function turn(glyph: SVGElement, button: Element) {
  if (glyph.hasAttribute('data-refresh-turn') || ownsSpin(glyph)) return
  glyph.setAttribute('data-refresh-turn', '')
  const onTurn = () => {
    if (
      glyph.isConnected &&
      button.isConnected &&
      isBusy(button) &&
      !ownsSpin(glyph)
    )
      return
    glyph.removeAttribute('data-refresh-turn')
    glyph.removeEventListener('animationiteration', onTurn)
    glyph.removeEventListener('animationcancel', stop)
  }
  const stop = () => {
    glyph.removeAttribute('data-refresh-turn')
    glyph.removeEventListener('animationiteration', onTurn)
    glyph.removeEventListener('animationcancel', stop)
  }
  glyph.addEventListener('animationiteration', onTurn)
  // Reduced motion (animation: none) or the glyph leaving mid-turn.
  glyph.addEventListener('animationcancel', stop)
  if (getComputedStyle(glyph).animationName === 'none') stop()
}

export function installRefreshTurn(doc: Document = document): () => void {
  const onClick = (event: MouseEvent) => {
    const target = event.target
    if (!(target instanceof Element)) return
    const button = target.closest('button, [role="button"]')
    if (!button) return
    const glyph = button.querySelector<SVGElement>(GLYPH)
    if (glyph) turn(glyph, button)
  }
  // Capture: pages that stop propagation still get the turn.
  doc.addEventListener('click', onClick, true)
  return () => doc.removeEventListener('click', onClick, true)
}
