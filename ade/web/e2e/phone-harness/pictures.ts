/** Pictures for the demo, drawn on the spot: a chart, a page, a diagram. */

type Draw = (canvas: CanvasRenderingContext2D, w: number, h: number) => void

function png(width: number, height: number, draw: Draw): string {
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  const context = canvas.getContext('2d')
  if (!context) return ''
  draw(context, width, height)
  return canvas.toDataURL('image/png').split(',')[1] ?? ''
}

const box = (
  c: CanvasRenderingContext2D,
  color: string,
  ...at: [number, number, number, number]
) => {
  c.fillStyle = color
  c.beginPath()
  c.roundRect(...at, 8)
  c.fill()
}

/** Failed deliveries by hour: what the person sends in "Webhook retries". */
export const failuresChart = () =>
  png(1200, 750, (c, w, h) => {
    box(c, '#ffffff', 0, 0, w, h)
    c.fillStyle = '#171717'
    c.font = '600 34px system-ui'
    c.fillText('Failed webhook deliveries', 48, 72)
    c.fillStyle = '#737373'
    c.font = '24px system-ui'
    c.fillText('Last 24 hours, by hour', 48, 110)
    const bars = [
      4, 6, 3, 5, 8, 12, 9, 14, 31, 58, 92, 120, 134, 118, 96, 71, 44, 28, 19,
      12, 9, 7, 6, 5,
    ]
    bars.forEach((n, i) => {
      box(
        c,
        n > 50 ? '#e5484d' : '#3b82f6',
        56 + i * 46,
        660 - n * 3.7,
        30,
        n * 3.7,
      )
    })
    c.fillStyle = '#737373'
    c.font = '20px system-ui'
    ;['00:00', '06:00', '12:00', '18:00'].forEach((hour, i) => {
      c.fillText(hour, 56 + i * 276, 700)
    })
  })

/** A page with a hero: "Hero image sizes", and the side panel's pictures. */
export const heroPage = (hue = 262) =>
  png(1280, 800, (c, w, h) => {
    const sky = c.createLinearGradient(0, 0, w, h)
    sky.addColorStop(0, `hsl(${hue} 70% 58%)`)
    sky.addColorStop(1, `hsl(${hue + 50} 80% 72%)`)
    c.fillStyle = sky
    c.fillRect(0, 0, w, h)
    box(c, 'rgba(255,255,255,.95)', 80, 60, w - 160, 64)
    box(c, 'rgba(255,255,255,.95)', 80, 220, 560, 56)
    box(c, 'rgba(255,255,255,.7)', 80, 300, 460, 28)
    box(c, 'rgba(255,255,255,.7)', 80, 344, 400, 28)
    box(c, '#111111', 80, 410, 190, 60)
    box(c, 'rgba(255,255,255,.85)', 740, 190, 460, 470)
  })

/** Three boxes and two arrows: what the agent sends back. */
export const retryDiagram = () =>
  png(1200, 420, (c, w, h) => {
    box(c, '#fafafa', 0, 0, w, h)
    ;['Deliver', 'Wait 2ⁿ s', 'Dead letter'].forEach((name, i) => {
      box(c, ['#dbeafe', '#ede9fe', '#fee2e2'][i], 60 + i * 390, 140, 300, 140)
      c.fillStyle = '#171717'
      c.font = '600 34px system-ui'
      c.textAlign = 'center'
      c.fillText(name, 210 + i * 390, 222)
    })
    c.strokeStyle = '#737373'
    c.lineWidth = 5
    for (const x of [370, 760]) {
      c.beginPath()
      c.moveTo(x, 210)
      c.lineTo(x + 66, 210)
      c.lineTo(x + 48, 196)
      c.moveTo(x + 66, 210)
      c.lineTo(x + 48, 224)
      c.stroke()
    }
  })

/** Bytes of a base64 text. */
export const sizeOf = (data: string) => Math.floor((data.length * 3) / 4)
