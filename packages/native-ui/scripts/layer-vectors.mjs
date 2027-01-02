/** The cases of vectors/layer.json (`layer` of catalog.json). */
import { hoverTop, inkOn, placeAbove } from '../src/layer.mjs'

const page = (width, top, bottom) => ({ width, top, bottom })
const COMPUTER = page(1000, 56, 800)
const PHONE = page(390, 100, 500)

/** `unique`: the rows as they are, held to have a name each of its own. */
export function layerVectors({ unique }) {
  const above = unique([
    ['a list as wide as its field', COMPUTER, [120, 690, 760, 94], [null, 200]],
    ['a panel with a width of its own, at its button', COMPUTER, [132, 740, 36, 36], [392, 270]],
    ['one that would go past the end moves in', COMPUTER, [800, 740, 36, 36], [392, 270]],
    ['one wider than the page', PHONE, [12, 420, 366, 80], [480, 120]],
    ['a Box from edge to edge', PHONE, [0, 420, 390, 80], [null, 120]],
    ['taller than the room: up to 8 under the title', PHONE, [12, 420, 366, 80], [null, 900]],
    ['no room over it, and more under it', COMPUTER, [132, 80, 36, 36], [300, 200]],
    ['little room over it, and less under it', page(390, 100, 260), [12, 200, 366, 50], [null, 200]],
    ['exactly the least there may be', COMPUTER, [12, 192, 366, 80], [null, 300]],
  ]).map(([name, p, box, wants]) => ({ name, page: p, box, wants, place: placeAbove({ page: p, box, wants }) }))
  const hover = unique([
    ['over the rows before it', [0, 400, 760, 60], 56],
    ['the first row of a list', [0, 60, 760, 60], 56],
    ['a row whose top is out of sight', [0, 20, 760, 300], 56],
  ]).map(([name, box, view]) => ({ name, box, view, top: hoverTop({ box, view }) }))
  const inks = unique([
    ['orange', '#F68D1F'],
    ['lower case', '#929cff'],
    ['green', '#4CC76F'],
    ['a deep blue', '#1D3A8A'],
    ['white', '#FFFFFF'],
    ['black', '#000000'],
    ['the last grey with light ink', '#757575'],
    ['the first grey with dark ink', '#767676'],
    ['three digits are no colour', '#FFF'],
    ['nor is a name', 'teal'],
    ['nor are eight', '#F68D1FFF'],
    ['none', null],
  ]).map(([name, fill]) => ({ name, fill, ink: inkOn(fill) }))
  return { above, hover, inks }
}
