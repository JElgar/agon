package app.agon

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONArray
import org.junit.Rule
import org.junit.Test

class TeamBuilderTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun feedProfileAndPreviewStates() {
        compose.onNodeWithText("Coming up").assertIsDisplayed()
        compose.onNodeWithText("63%").assertIsDisplayed()
        compose.onNodeWithText("Profile").performClick()
        compose.onNodeWithText("@mayaellis").assertIsDisplayed()
        compose.onNodeWithText("Your sports").assertIsDisplayed()
        compose.onNodeWithText("Feed").performClick()
        compose.onNodeWithContentDescription("Preview data").performClick()
        compose.onNodeWithText("Empty season").performClick()
        compose.onNodeWithText("Your feed is empty").performScrollTo().assertIsDisplayed()
        compose.onNodeWithContentDescription("Preview data").performClick()
        compose.onNodeWithText("Offline").performClick()
        compose.onNodeWithText("Retry").performClick()
        compose.onNodeWithText("Coming up").assertIsDisplayed()
    }

    @Test
    fun balancedDrawAndShuffle() {
        val assets = InstrumentationRegistry.getInstrumentation().context.assets
        val draws = JSONArray(assets.open("draws.json").bufferedReader().use { it.readText() })
        compose.onNodeWithContentDescription("Create").performClick()
        compose.onNodeWithText("Match").performClick()
        compose.onNodeWithText("Team builder").assertIsDisplayed()
        repeat(draws.length()) { index ->
            if (index > 0) {
                compose.onNodeWithText("Shuffle teams").performScrollTo().performClick()
            }
            val teams = draws.getJSONArray(index)
            listOf("Blues", "Reds").forEachIndexed { side, name ->
                val players = teams.getJSONArray(side)
                repeat(players.length()) { i ->
                    compose.onNodeWithContentDescription("$name, ${players.getString(i)}")
                        .performScrollTo().assertIsDisplayed()
                }
            }
        }
    }
}
