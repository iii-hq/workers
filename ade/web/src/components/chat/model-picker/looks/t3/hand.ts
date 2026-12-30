import { byText, type Hand } from '../hands'

export const hand: Hand = {
  toggle: (find, name) =>
    find(`[role="switch"][aria-label="${name}"]`) ??
    [
      ...(find('[data-model-picker-docked]') ?? document.body).querySelectorAll(
        'button[aria-pressed]',
      ),
    ].find((one) => one.textContent === name),
  fast: (find, name) => byText(find, name, 'Fast'),
  columnHasSpeed: false,
}
