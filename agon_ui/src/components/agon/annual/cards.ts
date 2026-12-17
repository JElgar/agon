import type { Annual, SportSeason } from '@/lib/annual'
import { sportLabel } from '@/lib/sports'
import { ball, circle, grain, ink, paper, racket, red, teal, yellow } from './artwork'

type Page =
  | { kind: 'cover' | 'record' }
  | { kind: 'sport' | 'streak'; season: SportSeason }
  | { kind: 'football'; game: NonNullable<Annual['football']> }
  | { kind: 'squash'; season: SportSeason; game: NonNullable<Annual['squash']> }
  | { kind: 'duo'; name: string; count: number }

export function chapters(a: Annual, teammate?: string) {
  const pages: Page[] = [{ kind: 'cover' }]
  for (const season of a.seasons) {
    if (season.sport === 'squash' && a.squash) {
      pages.push({ kind: 'squash', season, game: a.squash })
      continue
    }
    pages.push({ kind: 'sport', season })
    if (season.sport === 'football') {
      if (a.football) pages.push({ kind: 'football', game: a.football })
      if (season.streak >= 2) pages.push({ kind: 'streak', season })
      if (a.duo && teammate) pages.push({ kind: 'duo', name: teammate, count: a.duo.count })
    }
  }
  pages.push({ kind: 'record' })
  return pages
}

function plural(n: number, label: string) {
  return n + ' ' + label + (n === 1 ? '' : label === 'match' ? 'es' : 's')
}

export function drawCard(
  canvas: HTMLCanvasElement,
  annual: Annual,
  name: string,
  pages: Page[],
  index: number,
) {
  const page = pages[index]
  const c = canvas.getContext('2d')!
  c.setTransform(3, 0, 0, 3, 0, 0)
  const captions: string[] = []
  const isCourt = page.kind === 'squash' || (page.kind === 'sport' && page.season.sport === 'squash')
  const bg = isCourt ? teal : page.kind === 'streak' ? red : paper
  const fg = isCourt ? paper : ink
  const accent = isCourt ? yellow : bg === red ? paper : red

  function rect(x: number, y: number, w: number, h: number, colour = fg) {
    c.fillStyle = colour
    c.fillRect(x, y, w, h)
  }
  // Shrink long player and opponent names inside their print area.
  function text(
    value: string | number,
    y: number,
    size: number,
    face = 'Block',
    colour = fg,
    x = 180,
    width = 320,
    angle = 0,
  ) {
    const label = String(value)
    captions.push(label)
    c.save()
    c.translate(x, y)
    c.rotate(angle)
    c.textAlign = 'center'
    c.fillStyle = colour
    c.font = size + 'px Annual' + face + ', sans-serif'
    const adjusted = Math.min(size, Math.floor((size * width) / c.measureText(label).width))
    if (adjusted < size) c.font = Math.max(13, adjusted) + 'px Annual' + face + ', sans-serif'
    c.fillText(label, 0, 0, width)
    c.restore()
  }
  function small(value: string, y: number, colour = fg) {
    text(value.toUpperCase(), y, 13, 'Body', colour)
  }
  function ticket(game: NonNullable<Annual['football'] | Annual['squash']>, y: number) {
    rect(20, y, 320, 85, ink)
    small(game.date, y + 24, paper)
    text(game.result, y + 68, 40, 'Block', paper, 79, 95)
    text('vs ' + game.opponent, y + 61, 24, 'Big', paper, 227, 199)
    for (const x of [20, 340]) circle(c, x, y + 42, 7, bg)
  }
  function emblem(y: number) {
    const football = annual.seasons.some((s) => s.sport === 'football')
    const squash = annual.seasons.some((s) => s.sport === 'squash')
    if (squash) racket(c, football ? 222 : 198, y - 22, 0.48)
    if (football) ball(c, squash ? 138 : 180, y, 70, -0.3)
    if (!squash && !football) {
      circle(c, 180, y, 72, ink)
      circle(c, 180, y, 66, paper)
      text(annual.year, y + 22, 62, 'Block', ink)
    }
  }

  rect(0, 0, 360, 640, bg)
  circle(c, 29, 48, 9, accent)
  circle(c, 29, 48, 5, bg)
  text('Agon', 56, 26, 'Script', fg, 75, 65)
  text('THE MATCHDAY ANNUAL', 52, 12, 'Body', fg, 267, 148)
  rect(20, 70, 320, 1)
  rect(20, 584, 320, 1)
  text(name, 611, 16, 'Big', fg, 90, 140)
  text(annual.year + '   /   ' + String(index + 1).padStart(2, '0'), 611, 14, 'Body', fg, 295, 90)
  circle(c, 180, 606, 5, fg)
  const breakdown = annual.seasons.map((s) => s.played + ' ' + sportLabel(s.sport))
  switch (page.kind) {
    case 'cover':
      text('MATCHDAY', 188, 88)
      text('Annual', 224, 84, 'Script', red, 174, 310, -0.12)
      c.save()
      c.translate(263, 383)
      c.rotate(-0.37)
      for (let i = 0; i < 9; i++) rect(-410, -95 + i * 18, 410, 15 - i, red)
      c.restore()
      if (annual.seasons[0].sport === 'football') ball(c, 226, 397, 111, 0.28)
      else if (annual.seasons[0].sport === 'squash') racket(c, 235, 347, 0.98)
      else emblem(392)
      circle(c, 80, 304, 48, ink)
      text(annual.year, 313, 26, 'Script', paper, 80, 80, -0.25)
      small(
        annual.seasons.length > 3
          ? plural(annual.seasons.length, 'sport')
          : annual.seasons.map((s) => sportLabel(s.sport)).join('  +  '),
        565,
      )
      break
    case 'sport': {
      const s = page.season
      text(sportLabel(s.sport), 138, 56, 'Script')
      text(s.played, 348, 222, 'Block', accent)
      text(s.played === 1 ? 'MATCH PLAYED' : 'MATCHES PLAYED', 406, 44)
      const peak = Math.max(...s.months)
      s.months.forEach((n, i) => {
        const height = (n * 86) / peak
        rect(26 + i * 26, 520 - height, 21, height, n === peak ? accent : fg)
        text('JFMAMJJASOND'[i], 537, 11, 'Body', fg, 36 + i * 26)
      })
      small(
        [plural(s.wins, 'win'), plural(s.draws, 'draw'), s.played - s.wins - s.draws + ' lost'].join(
          '   /   ',
        ),
        567,
      )
      break
    }
    case 'football': {
      const g = page.game
      text('BEST GAME', 154, 76)
      text('of the year', 190, 46, 'Script', red, 175, 285, -0.085)
      for (let i = 0; i < 7; i++) rect(0, 238 + i * 17, 360, 11 - i, red)
      rect(119, 221, 122, 165, paper)
      ball(c, 64, 293, 52, -0.25)
      ball(c, 296, 293, 52, 0.4)
      text(g.total, 371, 180, 'Block', red, 180, 118)
      text(g.total === 1 ? 'GOAL CONTRIBUTION' : 'GOAL CONTRIBUTIONS', 426, 36)
      text(plural(g.goals, 'goal') + ' + ' + plural(g.assists, 'assist'), 463, 29, 'Script', red)
      ticket(g, 482)
      break
    }
    case 'squash': {
      const s = page.season
      text('SQUASH', 166, 97)
      text('Best game of the year', 205, 31, 'Script', yellow, 171, 305, -0.065)
      racket(c, 265, 285, 0.68)
      for (let i = 0; i < 5; i++) rect(0, 268 + 12 * i, 97, 7 - i, paper)
      circle(c, 100, 292, 35, ink)
      circle(c, 110, 280, 4, yellow)
      circle(c, 120, 287, 4, yellow)
      text(
        (plural(s.played, 'match') + '   /   ' + plural(s.wins, 'win')).toUpperCase(),
        365,
        14,
        'Body',
        paper,
        95,
        158,
      )
      ticket(page.game, 397)
      text(page.game.scores.join('   '), 537, 34, 'Big', yellow)
      small('Game scores', 562)
      break
    }
    case 'streak':
      text('WIN STREAK', 176, 70)
      text('Your longest run', 231, 39, 'Script', paper)
      ball(c, 180, 355, 102)
      text(page.season.streak + ' IN A ROW', 541, 68)
      break
    case 'duo': {
      text('DOUBLE ACT', 170, 70)
      text(name.split(' ')[0] + ' & ' + page.name.split(' ')[0], 222, 52, 'Script', red)
      const digits = String(page.count).padStart(2, '0')
      const w = 316 / digits.length
      c.save()
      c.translate(180, 372)
      c.rotate(-0.12)
      rect(-210, -111, 420, 222, red)
      for (let i = 0; i < digits.length; i++) {
        const x = -158 + i * w
        rect(x + 6, -98, w - 12, 196, ink)
        text(digits[i], 72, 167, 'Block', paper, x + w / 2, w - 18)
        rect(x + 6, -2, w - 12, 4, ink)
      }
      c.restore()
      text('Football matches on the same side', 550, 18, 'Body')
      break
    }
    case 'record': {
      text(name.toUpperCase(), 145, 59)
      text('Season record', 190, 43, 'Script', red)
      for (let i = 0; i < 6; i++) rect(0, 216 + i * 19, 360, 10, red)
      emblem(267)
      text(annual.played + (annual.played === 1 ? ' MATCH' : ' MATCHES'), 401, 57)
      if (breakdown.length <= 4) small(breakdown.join('   +   '), 431)
      else small(plural(breakdown.length, 'sport'), 431)
      rect(20, 445, 320, 1)
      const values = [annual.wins, annual.draws, annual.played - annual.wins - annual.draws]
      values.forEach((n, i) => {
        text(n, 491, 44, 'Big', ink, 75 + i * 105, 95)
        text(['WINS', 'DRAWS', 'LOSSES'][i], 512, 12, 'Body', ink, 75 + i * 105)
      })
      rect(20, 530, 320, 40, ink)
      const g = annual.football
      const line = g
        ? 'Best game   /   ' + plural(g.goals, 'goal') + ' + ' + plural(g.assists, 'assist')
        : annual.squash
          ? 'Best squash win   /   ' + annual.squash.result
          : annual.year + '   /   Matchday Annual'
      text(line, 557, 20, 'Script', paper, 180, 305)
    }
  }
  grain(c)
  return captions.join(' · ')
}
