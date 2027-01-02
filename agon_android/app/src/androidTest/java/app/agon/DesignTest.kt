package app.agon

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.agon.design.designTokens
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

class DesignTest {
    @Test
    fun adaptsTheSharedThemeToComposeUnits() {
        val tokens = designTokens()
        val primary = tokens.light.primary
        assertEquals(Color(primary.red.toInt(), primary.green.toInt(), primary.blue.toInt()), Design.light.primary)
        assertNotEquals(Design.light.canvas, Design.dark.canvas)
        assertEquals(tokens.sizes.cardRadius.toInt().dp, Design.cardRadius)
        assertEquals(tokens.typography.title.size.toInt().sp, Design.title.fontSize)
    }
}
