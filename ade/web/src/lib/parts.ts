/**
 * The name a shared part gives itself, for styles: `data-iii-part`, from the
 * list in `@iii-dev/console-ui/part-names`. Spread it before the caller's own
 * props, so a part built from another one (a chip is a badge) can say its own.
 *
 * `render` is for triggers and close buttons: drawn as another part they are
 * that part ("button"), so they only name themselves when nothing is given.
 */
export function part(name: string, render?: unknown) {
  return render ? undefined : { 'data-iii-part': name }
}

/** Marks what a person has to see to decide or to stop something. */
export function mustShow(what: 'approval' | 'question' | 'stop') {
  return { 'data-iii-must-show': what }
}
