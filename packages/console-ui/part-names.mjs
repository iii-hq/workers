/**
 * The names a style can hold on to: each of these parts writes its own as
 * `data-iii-part`, whatever library draws it and whatever its classes are.
 *
 * - The bare name is the thing itself (`menu` is the open menu, `select` the
 *   open list), what belongs to it follows after a dot (`menu.trigger`,
 *   `menu.item`).
 * - A button that opens a menu is still a `button`: the name says what
 *   something looks like. Only a trigger without a part of its own is called
 *   `menu.trigger`. What it opened is `aria-expanded="true"`.
 * - Names are only added, never renamed or taken away. A new one gets the
 *   next version, so a style can say which version it was made for.
 *
 * States: `data-open`, `data-closed`, `data-checked`, `data-highlighted` and
 * `data-disabled` are written by the menus, dialogs and fields themselves.
 * What two parts would call differently is ARIA: `aria-expanded`,
 * `aria-invalid`, `aria-busy`, and for the chosen one `chosenSelector` below.
 * `data-tone` (`success`, `warning`, `danger`, `info`, `accent`;
 * a status dot also has colours without a meaning), and
 * `data-variant` and `data-size` on a button say which kind it is.
 */
export const partNamesVersion = 1

/** Every name with the version it came in. */
export const partVersions = Object.freeze({
  avatar: 1,
  'avatar.image': 1,
  'avatar.fallback': 1,
  'avatar-group': 1,
  'avatar-group.count': 1,
  badge: 1,
  breadcrumb: 1,
  'breadcrumb.item': 1,
  'breadcrumb.page': 1,
  'breadcrumb.separator': 1,
  button: 1,
  card: 1,
  'card.header': 1,
  'card.title': 1,
  'card.description': 1,
  'card.action': 1,
  'card.body': 1,
  'card.footer': 1,
  'card.highlight': 1,
  checkbox: 1,
  'checkbox.mark': 1,
  chip: 1,
  dialog: 1,
  'dialog.backdrop': 1,
  'dialog.trigger': 1,
  'dialog.close': 1,
  'dialog.header': 1,
  'dialog.title': 1,
  'dialog.description': 1,
  'dialog.footer': 1,
  empty: 1,
  'empty.icon': 1,
  'empty.title': 1,
  'empty.description': 1,
  'empty.actions': 1,
  eyebrow: 1,
  field: 1,
  'field.label': 1,
  'field.description': 1,
  'field.error': 1,
  'fold-out': 1,
  'fold-out.trigger': 1,
  'fold-out.content': 1,
  input: 1,
  'input-group': 1,
  'input-group.addon': 1,
  kbd: 1,
  'kbd-group': 1,
  list: 1,
  'list.group': 1,
  'list.label': 1,
  'list.item': 1,
  'list.icon': 1,
  'list.title': 1,
  'list.description': 1,
  'list.meta': 1,
  'live-badge': 1,
  menu: 1,
  'menu.trigger': 1,
  'menu.group': 1,
  'menu.label': 1,
  'menu.item': 1,
  'menu.checkbox-item': 1,
  'menu.radio-item': 1,
  'menu.submenu-trigger': 1,
  'menu.tick': 1,
  'menu.shortcut': 1,
  'menu.separator': 1,
  'meta-row': 1,
  'action-line': 1,
  'nav.item': 1,
  'page.header': 1,
  'page.main': 1,
  'page.body': 1,
  'page.sidebar': 1,
  panel: 1,
  'panel.header': 1,
  'panel.body': 1,
  popover: 1,
  'popover.trigger': 1,
  'popover.header': 1,
  'popover.title': 1,
  'popover.description': 1,
  progress: 1,
  'progress.track': 1,
  'progress.bar': 1,
  'progress.label': 1,
  'progress.value': 1,
  radio: 1,
  'radio-group': 1,
  'radio.mark': 1,
  segmented: 1,
  'segmented.item': 1,
  select: 1,
  'select.trigger': 1,
  'select.value': 1,
  'select.group': 1,
  'select.label': 1,
  'select.item': 1,
  'select.tick': 1,
  'select.separator': 1,
  separator: 1,
  'settings.section': 1,
  'settings.section-title': 1,
  'settings.section-description': 1,
  'settings.list': 1,
  'settings.row': 1,
  'settings.label': 1,
  'settings.description': 1,
  'settings.control': 1,
  sheet: 1,
  'sheet.backdrop': 1,
  'sheet.trigger': 1,
  'sheet.close': 1,
  'sheet.list': 1,
  'sheet.label': 1,
  'sheet.item': 1,
  'sheet.radio-item': 1,
  'sheet.tick': 1,
  'sheet.header': 1,
  'sheet.title': 1,
  'sheet.description': 1,
  'sheet.footer': 1,
  skeleton: 1,
  slider: 1,
  'slider.track': 1,
  'slider.thumb': 1,
  'status-bar': 1,
  'status-dot': 1,
  'status-panel': 1,
  switch: 1,
  'switch.thumb': 1,
  table: 1,
  'table.frame': 1,
  'table.header': 1,
  'table.body': 1,
  'table.footer': 1,
  'table.row': 1,
  'table.column': 1,
  'table.cell': 1,
  'table.caption': 1,
  tabs: 1,
  'tabs.list': 1,
  'tabs.tab': 1,
  'tabs.panel': 1,
  textarea: 1,
  toggle: 1,
  toolbar: 1,
  tooltip: 1,
  'tooltip.trigger': 1,
  'tree.item': 1,
})

export const partNames = Object.freeze(Object.keys(partVersions))

/**
 * The chosen row, tab, segment or entry, whichever part it is:
 * `[data-iii-part="menu.radio-item"]${chosenSelector}`. In a navigation being
 * searched `aria-selected` is the row under the arrow keys, so there only
 * `aria-current` counts. A pressed button counts as chosen.
 */
export const chosenSelector =
  ':is([aria-selected="true"]:not([data-iii-part="nav.item"]), [aria-checked="true"], [aria-pressed="true"], [aria-current="true"], [aria-current="page"], [data-state="selected"], [data-selected]:not([data-selected="false"]))'

/**
 * What a person has to see to decide or to stop something, written as
 * `data-iii-must-show`. A style may draw it differently, but never hide,
 * cover or shrink it away: a check can find it without knowing the part.
 */
export const mustShowNames = Object.freeze(['approval', 'question', 'stop'])

export default partNames
