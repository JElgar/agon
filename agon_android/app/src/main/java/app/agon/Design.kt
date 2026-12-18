package app.agon

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.agon.design.ColorTokens
import app.agon.design.FontFace
import app.agon.design.Rgb
import app.agon.design.TextToken
import app.agon.design.designTokens

private fun Rgb.color() = Color(red.toInt(), green.toInt(), blue.toInt())

private fun TextToken.style(): TextStyle {
    val resource = when (face) {
        FontFace.FRAUNCES -> R.font.fraunces
        FontFace.DM_SANS -> R.font.dmsans
        FontFace.DM_SANS_REGULAR -> R.font.dmsans_regular
        FontFace.DM_SANS_SEMIBOLD -> R.font.dmsans_semibold
        FontFace.DM_SANS_BOLD -> R.font.dmsans_bold
        FontFace.BRICOLAGE_GROTESQUE -> R.font.bricolagegrotesque
        FontFace.BRICOLAGE_GROTESQUE_EXTRABOLD -> R.font.bricolagegrotesque_extrabold
    }
    return TextStyle(fontFamily = FontFamily(Font(resource)), fontSize = size.toInt().sp,
        lineHeight = lineHeight.toInt().sp)
}

class Palette(tokens: ColorTokens) {
    val bannerBorder = tokens.bannerBorder.color()
    val bannerText = tokens.bannerText.color()
    val bannerAccent = tokens.bannerAccent.color()
    val success = tokens.success.color()
    val successTint = tokens.successTint.color()
    val canvas = tokens.canvas.color()
    val card = tokens.card.color()
    val ink = tokens.ink.color()
    val secondary = tokens.secondary.color()
    val rule = tokens.rule.color()
    val primary = tokens.primary.color()
    val onPrimary = tokens.onPrimary.color()
    val blue = tokens.blue.color()
    val blueTint = tokens.blueTint.color()
    val clay = tokens.clay.color()
    val redKit = tokens.redKit.color()
}

object Design {
    // One UniFFI call per process, including both system appearances.
    private val tokens = designTokens()
    val light = Palette(tokens.light)
    val dark = Palette(tokens.dark)

    val xs = tokens.sizes.xs.toInt().dp
    val sm = tokens.sizes.sm.toInt().dp
    val md = tokens.sizes.md.toInt().dp
    val lg = tokens.sizes.lg.toInt().dp
    val xl = tokens.sizes.xl.toInt().dp
    val cardRadius = tokens.sizes.cardRadius.toInt().dp
    val buttonRadius = tokens.sizes.buttonRadius.toInt().dp
    val pageInset = tokens.sizes.pageInset.toInt().dp
    val feedAvatar = tokens.sizes.feedAvatar.toInt().dp
    val profileAvatar = tokens.sizes.profileAvatar.toInt().dp
    val iconBadge = tokens.sizes.iconBadge.toInt().dp
    val dateBadge = tokens.sizes.dateBadge.toInt().dp
    val border = tokens.sizes.border.toInt().dp
    val avatar = tokens.sizes.avatar.toInt().dp
    val contentWidth = tokens.sizes.contentWidth.toInt().dp
    val upcomingWidth = tokens.sizes.upcomingWidth.toInt().dp
    val brandRing = tokens.sizes.brandRing.toInt().dp
    val ringStroke = tokens.sizes.ringStroke.toInt().dp
    val teamDot = tokens.sizes.teamDot.toInt().dp

    val brand = tokens.typography.brand.style()
    val title = tokens.typography.title.style()
    val heading = tokens.typography.heading.style()
    val profileName = tokens.typography.profileName.style()
    val metric = tokens.typography.metric.style()
    val tileTitle = tokens.typography.tileTitle.style()
    val matchTitle = tokens.typography.matchTitle.style()
    val greeting = tokens.typography.greeting.style()
    val body = tokens.typography.body.style()
    val detail = tokens.typography.detail.style()
    val caption = tokens.typography.caption.style()
    val badge = tokens.typography.badge.style()
}

@Composable
fun AgonTheme(content: @Composable (Palette) -> Unit) {
    val dark = isSystemInDarkTheme()
    val colors = if (dark) Design.dark else Design.light
    val base = if (dark) darkColorScheme() else lightColorScheme()
    MaterialTheme(
        colorScheme = base.copy(
            primary = colors.primary,
            onPrimary = colors.onPrimary,
            primaryContainer = colors.blueTint,
            onPrimaryContainer = colors.blue,
            background = colors.canvas,
            onBackground = colors.ink,
            surface = colors.card,
            onSurface = colors.ink,
            onSurfaceVariant = colors.secondary,
            outlineVariant = colors.rule
        ),
        typography = Typography(
            headlineLarge = Design.title,
            titleLarge = Design.heading,
            bodyLarge = Design.body,
            bodySmall = Design.caption,
            labelLarge = Design.body
        ),
        shapes = Shapes(
            medium = RoundedCornerShape(Design.buttonRadius),
            large = RoundedCornerShape(Design.cardRadius)
        )
    ) { content(colors) }
}
