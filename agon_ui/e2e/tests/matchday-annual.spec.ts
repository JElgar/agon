import { readFile } from 'node:fs/promises'
import { test, expect } from '@playwright/test'

// Use the signed-in viewer but a fixed season, independent of other tests'
// matches or the time at which OpenSearch finishes indexing their results.
test('annual ranks personal performances across pages and saves the selected card', async ({ page }) => {
  const year = new Date().getFullYear()
  const date = year + '-05-15T12:00:00Z'
  const fixture = {
    starts_at: date,
    sides: [
      { id: 'away', name: 'United' },
      { id: 'home', name: 'Rovers' },
    ],
    viewer_lineup: { side_id: 'home', teammate_user_ids: [] },
  }
  const squash = (id: string, us: number[], them: number[], winner = 'home') => ({
    ...fixture,
    id,
    match_type: 'squash',
    confirmed_score: {
      winner_side_id: winner,
      score: { type: 'Sets', entries: { away: them, home: us } },
    },
  })
  await page.route('**/api/matches?*', (route) => {
    const q = new URL(route.request().url()).searchParams
    const user_id = q.get('participant')
    if (!q.has('from') || Date.parse(q.get('to')!) < Date.parse(date))
      return route.fulfill({ json: { items: [] } })
    const football = (id: string, goals: number, assists: number) => ({
      ...fixture,
      id,
      match_type: 'football',
      confirmed_score: {
        winner_side_id: 'home',
        score: {
          type: 'Football',
          score: { home: 6, away: 2 },
          players: { p: { user_id, name: 'Me' } },
          goals: [
            ...Array(goals).fill({ scorer_player_id: 'p', side_id: 'home' }),
            ...Array(assists).fill({ assist_player_id: 'p', side_id: 'home' }),
            { own_goal: true, scorer_player_id: 'p', side_id: 'away' },
          ],
        },
      },
    })
    return route.fulfill({
      json:
        q.get('cursor') === 'next'
          ? {
              items: [
                football('most-contributions', 2, 3),
                squash('best', [11, 11, 11], [5, 7, 8]),
                squash('lost', [2, 1, 3], [11, 11, 11], 'away'),
                { ...football('invited', 6, 0), viewer_lineup: undefined },
                { ...fixture, id: 'pending', match_type: 'football' },
              ],
            }
          : {
              items: [
                football('most-goals', 4, 0),
                football('second', 0, 1),
                football('third', 0, 2),
                squash('narrow', [11, 11, 11], [9, 9, 9]),
                squash('bigger-points-margin', [11, 11, 9, 11], [1, 2, 11, 1]),
              ],
              next_cursor: 'next',
            },
    })
  })
  await page.goto('/profile')
  await page.getByRole('button', { name: /Matchday Annual/ }).click()
  const story = page.getByRole('dialog')
  const card = story.getByRole('img')
  const next = () => story.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(card).toHaveAccessibleName(/FOOTBALL.*SQUASH/)
  await next()
  await expect(card).toHaveAccessibleName(/4 · MATCHES PLAYED/)
  await next()
  await expect(card).toHaveAccessibleName(/5 · GOAL CONTRIBUTIONS · 2 goals \+ 3 assists/)
  await expect(story.getByRole('link')).toHaveAttribute('href', '/matches/most-contributions')
  await next()
  await expect(card).toHaveAccessibleName(/4 IN A ROW/)
  await next()
  await expect(card).toHaveAccessibleName(/3–0 · vs United · 11–5 +11–7 +11–8/)
  await expect(story.getByRole('link')).toHaveAttribute('href', '/matches/best')
  const download = page.waitForEvent('download')
  await story.getByText('Save PNG').click()
  const exported = await download
  expect(exported.suggestedFilename()).toContain('squash.png')
  // Even a save during the return should contain the completed scorecard.
  const png = await readFile(await exported.path())
  expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([1080, 1920])
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await expect(card).toHaveAttribute('width', '1080')
  const identical = await card.evaluate(
    (el, saved) => (el as HTMLCanvasElement).toDataURL() === saved,
    'data:image/png;base64,' + png.toString('base64'),
  )
  expect(identical).toBe(true)
  await next()
  await expect(card).toHaveAccessibleName(/8 MATCHES.*7 · WINS/)
  await story.getByLabel('Previous year').click()
  await expect(story.getByText(/No confirmed matches/)).toBeVisible()
})

test('a football draw without a goal log has no invented best game or extra chapters', async ({
  page,
}) => {
  await page.route('**/api/matches?*', (route) => {
    const q = new URL(route.request().url()).searchParams
    const match = {
      id: 'manual',
      match_type: 'football',
      starts_at: new Date().toISOString(),
      viewer_lineup: { side_id: 'a', teammate_user_ids: [] },
      confirmed_score: { score: { type: 'Football', score: { a: 1, b: 1 } } },
    }
    return route.fulfill({ json: { items: q.has('from') ? [match, match] : [] } })
  })
  await page.goto('/profile')
  await page.getByRole('button', { name: /Matchday Annual/ }).click()
  const story = page.getByRole('dialog')
  await expect(story.getByText('1 / 3')).toBeVisible()
  await story.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(story.getByRole('img')).toHaveAccessibleName(/1 · MATCH PLAYED.*1 DRAW/)
  await story.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(story.getByRole('img')).toHaveAccessibleName(/Season record · 1 MATCH · 1 FOOTBALL/)
  await expect(story.getByRole('link')).toHaveCount(0)
})
