/** What the score banner burned into the recording shows. */
export interface OverlayState {
  home: string
  away: string
  homeScore: number
  awayScore: number
  homeColour?: string
  awayColour?: string
  /** Match clock such as "63'" or "HT"; empty for sports without one. */
  clock: string
}

const FALLBACK_COLOUR = '#64748b'

function fit(ctx: CanvasRenderingContext2D, text: string, maxWidth: number): string {
  if (ctx.measureText(text).width <= maxWidth) return text
  let t = text
  while (t.length > 1 && ctx.measureText(`${t}…`).width > maxWidth) t = t.slice(0, -1)
  return `${t}…`
}

/**
 * Draws the scoreboard banner in the top-left of the frame. Sizes scale with
 * the shorter side so it reads the same on a portrait phone and a landscape
 * one.
 */
export function drawScoreOverlay(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  state: OverlayState,
): void {
  const unit = Math.min(width, height) / 100
  const rowH = unit * 7
  const x = unit * 3
  const y = unit * 3
  const nameW = unit * 30
  const scoreW = unit * 7
  const clockW = state.clock ? unit * 11 : 0
  const total = nameW + scoreW * 2 + clockW + unit * 2

  ctx.save()
  ctx.font = `700 ${unit * 3.6}px system-ui, -apple-system, sans-serif`
  ctx.textBaseline = 'middle'

  const rows: [string, number, string | undefined][] = [
    [state.home, state.homeScore, state.homeColour],
    [state.away, state.awayScore, state.awayColour],
  ]
  rows.forEach(([name, score, colour], i) => {
    const top = y + i * rowH
    ctx.fillStyle = 'rgba(15, 23, 42, 0.82)'
    ctx.fillRect(x, top, total - scoreW - clockW, rowH)
    ctx.fillStyle = colour ?? FALLBACK_COLOUR
    ctx.fillRect(x, top, unit * 1.2, rowH)
    ctx.fillStyle = '#ffffff'
    ctx.textAlign = 'left'
    ctx.fillText(fit(ctx, name, nameW - unit * 3), x + unit * 2.4, top + rowH / 2)
    ctx.fillStyle = '#ffffff'
    ctx.fillRect(x + total - scoreW - clockW, top, scoreW, rowH)
    ctx.fillStyle = '#0f172a'
    ctx.textAlign = 'center'
    ctx.fillText(String(score), x + total - scoreW / 2 - clockW, top + rowH / 2)
  })

  if (state.clock) {
    ctx.fillStyle = 'rgba(15, 23, 42, 0.82)'
    ctx.fillRect(x + total - clockW, y, clockW, rowH * 2)
    ctx.fillStyle = '#ffffff'
    ctx.textAlign = 'center'
    ctx.fillText(state.clock, x + total - clockW / 2, y + rowH)
  }
  ctx.restore()
}
