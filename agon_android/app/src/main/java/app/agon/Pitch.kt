package app.agon

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.dp
import app.agon.core.Team

private val positions = listOf(
    Offset(.14f, .5f), Offset(.28f, .25f), Offset(.28f, .75f), Offset(.4f, .5f)
)

// The accessible roster is in the cards. Keep the decorative pitch in formation.
@Composable
fun Pitch(teams: List<Team>, colors: Palette) {
    BoxWithConstraints(
        Modifier.fillMaxWidth().aspectRatio(2.25f)
            .background(colors.blueTint, RoundedCornerShape(Design.cardRadius))
            .clearAndSetSemantics {}
    ) {
        Canvas(Modifier.fillMaxSize()) {
            val line = colors.blue.copy(alpha = .28f)
            val stroke = Stroke(1.5.dp.toPx())
            val inset = Design.md.toPx()
            val w = size.width
            val h = size.height
            drawRoundRect(
                line, Offset(inset, inset), Size(w - 2 * inset, h - 2 * inset),
                CornerRadius(Design.sm.toPx()), style = stroke
            )
            drawLine(line, Offset(w / 2, inset), Offset(w / 2, h - inset), stroke.width)
            drawCircle(line, h * .16f, style = stroke)
            for (x in listOf(inset, w - inset - w * .12f)) {
                drawRect(line, Offset(x, h * .3f), Size(w * .12f, h * .4f), style = stroke)
            }
        }
        val diameter = minOf(Design.avatar, maxWidth * .1f)
        val size = with(LocalDensity.current) { Design.caption.fontSize.value.dp.toSp() }
        teams.forEachIndexed { side, team ->
            val fill = if (side == 0) colors.primary else colors.redKit
            team.ids.forEachIndexed { i, id ->
                val point = positions[i]
                val x = if (side == 0) point.x else 1f - point.x
                Box(
                    Modifier.offset(maxWidth * x - diameter / 2, maxHeight * point.y - diameter / 2)
                        .size(diameter).background(fill, CircleShape).border(2.dp, colors.card, CircleShape),
                    contentAlignment = Alignment.Center
                ) {
                    Text(id.take(1), style = Design.caption, fontSize = size, color = colors.onPrimary)
                }
            }
        }
    }
}
