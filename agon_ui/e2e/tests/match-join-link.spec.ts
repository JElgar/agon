import { test, expect } from '@playwright/test'
import { requireEnv } from '../support/env'
import { logFootballMatch, uniqueSuffix } from '../support/logMatch'
import { signInSecondAccount, signedOut } from '../support/secondAccount'

/**
 * Regression coverage for a bug in the join-link landing screen
 * (`JoinMatchPage`): for a link scoped to "Any side, or unassigned", the
 * side picker defaults to (and visually shows) "Unassigned — pick a side
 * later" pre-selected, but the Join button stayed disabled regardless — an
 * untouched picker and an explicit "unassigned" pick were indistinguishable
 * (`sideId === undefined` either way), and the button's `canSubmit` check
 * only ever treated an *explicit side* as ready to submit.
 *
 * Drives the real flow end to end: create a match (default
 * `allow_unassigned: true`), mint a general join link from the match's "Join
 * links" dialog, then land on it as a *different*, real signed-in account and
 * confirm joining unassigned actually works.
 */
test.describe('match join links', () => {
  test('joining unassigned via a general join link', async ({ page, browser }) => {
    const opponentName = `E2E Away ${uniqueSuffix()}`
    const { name } = await logFootballMatch(page, { opponentName })

    await page.getByText(name, { exact: true }).first().click()
    await expect(page).toHaveURL(/\/matches\/[^/]+$/)

    // Open "Join links" (on the Teams tab) and mint one with the default scope — "Any side, or
    // unassigned" (`sidesChoice: 'any'`, `allowUnassigned: true`) — the exact
    // shape that triggered the bug.
    await page.getByRole('tab', { name: 'Teams' }).click()
    await page.getByRole('button', { name: 'Join links' }).click()
    const [createResponse] = await Promise.all([
      page.waitForResponse(
        (res) => res.request().method() === 'POST' && res.url().includes('/join-links'),
      ),
      page.getByRole('button', { name: 'Create link', exact: true }).click(),
    ])
    const { token } = await createResponse.json()
    expect(token).toBeTruthy()
    await page.getByRole('button', { name: 'Done', exact: true }).click()

    // A second, independent signed-in account lands on the link itself — its
    // own throwaway context, never touching the primary account's saved
    // storage state (see e2e/README.md's "Provisioning the secondary
    // account"). Narrow viewport: an unassigned player only ever shows up in
    // the match page's mobile tab layout — the side-by-side desktop columns
    // have no room for an "Unassigned" section at all (see
    // `RosterTabs`'s doc comment) — so this is also how the confirmation
    // below finds them.
    const joinerContext = await browser.newContext({
      ...signedOut,
      viewport: { width: 400, height: 800 },
    })
    const joinerPage = await joinerContext.newPage()
    const joinerName = await signInSecondAccount(joinerPage, {
      email: requireEnv('E2E_SECONDARY_EMAIL'),
      password: requireEnv('E2E_TEST_PASSWORD'),
    })

    await joinerPage.goto(`/join/${token}`)
    await expect(joinerPage.getByRole('heading', { name: 'Join this game' })).toBeVisible()

    const joinButton = joinerPage.getByRole('button', { name: 'Join', exact: true })
    // The regression lived here: landing unassigned is the picker's own
    // default (nothing needs picking), so the button should already be
    // enabled — before the fix it stayed disabled until a specific side was
    // chosen, which "Unassigned" itself never counted as.
    await expect(joinButton).toBeEnabled()

    // Also exercise picking it explicitly, not just relying on the default.
    await joinerPage
      .getByLabel('Which side?')
      .selectOption({ label: 'Unassigned — pick a side later' })
    await expect(joinButton).toBeEnabled()

    await joinButton.click()
    await expect(joinerPage).toHaveURL(/\/matches\/[^/]+$/)
    await joinerPage.getByRole('tab', { name: 'Unassigned' }).click()
    await expect(joinerPage.getByText(joinerName).first()).toBeVisible()

    await joinerContext.close()
  })

  test('revisiting a join link after already joining goes straight to the match', async ({
    page,
    browser,
  }) => {
    const opponentName = `E2E Away ${uniqueSuffix()}`
    const { name } = await logFootballMatch(page, { opponentName })

    await page.getByText(name, { exact: true }).first().click()
    await expect(page).toHaveURL(/\/matches\/[^/]+$/)
    const matchUrl = page.url()

    await page.getByRole('tab', { name: 'Teams' }).click()
    await page.getByRole('button', { name: 'Join links' }).click()
    const [createResponse] = await Promise.all([
      page.waitForResponse(
        (res) => res.request().method() === 'POST' && res.url().includes('/join-links'),
      ),
      page.getByRole('button', { name: 'Create link', exact: true }).click(),
    ])
    const { token } = await createResponse.json()
    expect(token).toBeTruthy()
    await page.getByRole('button', { name: 'Done', exact: true }).click()

    const joinerContext = await browser.newContext({
      ...signedOut,
      viewport: { width: 400, height: 800 },
    })
    const joinerPage = await joinerContext.newPage()
    const joinerName = await signInSecondAccount(joinerPage, {
      email: requireEnv('E2E_SECONDARY_EMAIL'),
      password: requireEnv('E2E_TEST_PASSWORD'),
    })

    await joinerPage.goto(`/join/${token}`)
    await expect(joinerPage.getByRole('heading', { name: 'Join this game' })).toBeVisible()
    await joinerPage.getByRole('button', { name: 'Join', exact: true }).click()
    await expect(joinerPage).toHaveURL(/\/matches\/[^/]+$/)

    // Same account, same link, again — already on the roster, so the invite
    // screen should never reappear; it should land straight on the match
    // instead (the server would just bounce a second join attempt as a 409).
    await joinerPage.goto(`/join/${token}`)
    await expect(joinerPage).toHaveURL(matchUrl)
    await expect(joinerPage.getByRole('heading', { name: 'Join this game' })).not.toBeVisible()

    // And the roster wasn't touched a second time.
    await joinerPage.getByRole('tab', { name: 'Unassigned' }).click()
    await expect(joinerPage.getByText(joinerName)).toHaveCount(1)

    await joinerContext.close()
  })
})
