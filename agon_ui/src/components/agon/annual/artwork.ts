import anton from '@fontsource/anton/files/anton-latin-400-normal.woff2'
import fraunces from '@fontsource/fraunces/files/fraunces-latin-600-italic.woff2'
import dmSans from '@fontsource/dm-sans/files/dm-sans-latin-500-normal.woff2'
import bricolage from '@fontsource/bricolage-grotesque/files/bricolage-grotesque-latin-800-normal.woff2'

// The preview and PNG use the same 360 × 640 design grid at 3x resolution.
// Load the four typefaces only when the player opens their annual.
let fonts: Promise<unknown> | undefined
export function loadFonts() {
  return (fonts ??= Promise.allSettled(
    Object.entries({ Block: anton, Script: fraunces, Body: dmSans, Big: bricolage }).map(
      async ([face, url]) => {
        const font = new FontFace('Annual' + face, 'url(' + url + ')')
        document.fonts.add(await font.load())
      },
    ),
  ))
}

export const ink = '#201e1a',
  paper = '#f8edd4',
  red = '#e63c20',
  teal = '#006454',
  yellow = '#ffd331'
type Context = CanvasRenderingContext2D

function paint(c: Context, d: string, fill?: string, stroke?: string, width = 1) {
  const path = new Path2D(d)
  if (fill) {
    c.fillStyle = fill
    c.fill(path)
  }
  if (stroke) {
    c.strokeStyle = stroke
    c.lineWidth = width
    c.stroke(path)
  }
}

export function circle(c: Context, x: number, y: number, r: number, colour: string) {
  c.fillStyle = colour
  c.beginPath()
  c.arc(x, y, r, 0, Math.PI * 2)
  c.fill()
}

export function ball(c: Context, x: number, y: number, r: number, angle = 0) {
  c.save()
  c.translate(x, y)
  c.scale(r / 100, r / 100)
  c.rotate(angle)
  circle(c, 0, 0, 102, ink)
  circle(c, 0, 0, 98, paper)
  c.clip()
  for (let i = 0; i < 5; i++) {
    c.rotate((Math.PI * 2) / 5)
    paint(
      c,
      'M0 -40 Q-4 -59 0 -77 M0 -77 Q23 -79 43 -88 M0 -77 Q-22 -79 -43 -88 M38 -14 Q58 -12 69 -24',
      undefined,
      ink,
      2,
    )
    paint(
      c,
      'M0 -73 Q16 -72 33 -60 L62 -68 Q50 -90 25 -95 L-2 -96 Q-20 -96 -37 -91 L-53 -76 L-32 -61Z',
      ink,
    )
    for (let k = 0; k < 9; k++)
      paint(
        c,
        `M${5 + k * 3} ${-69 + k * 1.45} q6 3 ${7 + k * 0.55} ${5 + k * 1.1}`,
        undefined,
        ink,
        0.85,
      )
  }
  paint(c, 'M0 -42 L40 -13 L25 33 L-25 33 L-40 -13Z', ink)
  for (let i = 0; i < 20; i++)
    paint(
      c,
      `M${-87 + i * 3} ${39 + i * 2.7} Q${35 + i} ${111 - i * 0.9} 93 ${-25 + i * 2.6}`,
      undefined,
      ink,
      1.15,
    )
  c.restore()
}

export function racket(c: Context, x: number, y: number, scale: number, swing = 0) {
  c.save()
  c.translate(x, y)
  c.rotate(0.68)
  // Pivot at the grip so the head travels in an arc.
  c.translate(0, 212 * scale)
  c.rotate(swing)
  c.translate(0, -212 * scale)
  c.scale(scale, scale)
  paint(c, 'M-53 55 Q-5 115 -6 156 L6 156 Q5 115 53 55Z', teal, paper, 7)
  c.fillStyle = ink
  c.fillRect(-8, 144, 16, 108)
  for (let i = 0; i < 13; i++) paint(c, 'M-8 ' + (151 + i * 7) + 'l16 6', undefined, paper, 1.6)
  c.beginPath()
  c.ellipse(0, 0, 65, 94, 0, 0, Math.PI * 2)
  c.fillStyle = teal
  c.fill()
  c.strokeStyle = ink
  c.lineWidth = 12
  c.stroke()
  c.strokeStyle = paper
  c.lineWidth = 7
  c.stroke()
  for (let d = -8; d <= 8; d++) {
    const h = Math.sqrt(1 - (d / 9) ** 2)
    paint(c, `M${d * 6.8} ${-89 * h}v${178 * h} M${-60 * h} ${d * 10}h${120 * h}`, undefined, paper, 1.4)
  }
  c.restore()
}

// A fixed pattern keeps the paper texture identical on every repaint.
function paperTile() {
  const tile = document.createElement('canvas')
  tile.width = tile.height = 160
  const ctx = tile.getContext('2d')!
  const dots = ctx.createImageData(160, 160)
  let seed = 42
  for (let i = 3; i < dots.data.length; i += 4) {
    seed = (seed * 16807) % 2147483647
    dots.data[i] = seed % 17
  }
  ctx.putImageData(dots, 0, 0)
  return tile
}

let tile: HTMLCanvasElement | undefined
export function grain(c: Context) {
  tile ??= paperTile()
  c.fillStyle = c.createPattern(tile, 'repeat')!
  c.fillRect(0, 0, 360, 640)
}
