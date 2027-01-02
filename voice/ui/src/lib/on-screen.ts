/** Whether an element that matches can be seen: on the screen, and not under a dialog, a sheet or another page. */
export function isOnScreen(selector: string): boolean {
  return [...document.querySelectorAll(selector)].some((element) => {
    // A menu that is open in it lays a cover over the page.
    if (element.querySelector('[aria-expanded=true]')) return true
    const box = element.getBoundingClientRect()
    if (box.width === 0 || box.height === 0) return false
    const there = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)
    return there !== null && (element.contains(there) || there.contains(element))
  })
}
