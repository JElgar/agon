package app.agon

import android.content.Context
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.unit.dp
import app.agon.core.Player
import app.agon.core.Team
import app.agon.core.autoAssign
import org.json.JSONArray

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            val dark = isSystemInDarkTheme()
            MaterialTheme(colorScheme = if (dark) darkColorScheme() else lightColorScheme()) {
                TeamBuilder(if (dark) Palette.dark else Palette.light)
            }
        }
    }
}

private fun loadRoster(context: Context): List<Player> {
    val roster = JSONArray(context.assets.open("roster.json").bufferedReader().use { it.readText() })
    require(roster.length() == 8) { "The sample pitch supports four players per side" }
    return List(roster.length()) { i ->
        val player = roster.getJSONObject(i)
        Player(
            player.getString("id"), player.getInt("rating"),
            player.getInt("confidence").toUInt(), player.getInt("matches").toUInt()
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun TeamBuilder(colors: Palette) {
    var draw by rememberSaveable { mutableLongStateOf(1L) }
    var showInfo by rememberSaveable { mutableStateOf(false) }
    val context = LocalContext.current
    val teams = remember(draw) {
        runCatching { autoAssign(loadRoster(context), draw.toULong()) }.getOrNull()
    }

    Scaffold(
        containerColor = colors.canvas,
        contentColor = colors.ink,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = colors.canvas, titleContentColor = colors.ink
                ),
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.size(16.dp).border(3.dp, colors.blue, CircleShape))
                        Spacer(Modifier.width(Design.sm))
                        Text("Agon", style = Design.brand)
                    }
                },
                actions = {
                    IconButton(onClick = { showInfo = true }) {
                        Icon(painterResource(R.drawable.ic_info), "How teams are built", tint = colors.blue)
                    }
                }
            )
        }
    ) { insets ->
        Box(Modifier.fillMaxSize().padding(insets), contentAlignment = Alignment.TopCenter) {
            Column(
                Modifier.widthIn(max = 580.dp).fillMaxWidth()
                    .verticalScroll(rememberScrollState()).padding(Design.lg),
                verticalArrangement = Arrangement.spacedBy(Design.lg)
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(Design.xs)) {
                    Text("Team builder", Modifier.semantics { heading() }, style = Design.title)
                    Text(
                        "Football  ·  4 v 4  ·  Draw $draw",
                        Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                        color = colors.secondary, style = Design.body
                    )
                }
                if (teams == null) {
                    Text("Couldn’t build teams", style = Design.body)
                } else {
                    Pitch(teams, colors)
                    if (LocalDensity.current.fontScale > 1.3f) {
                        TeamCard(teams[0], "Blues", colors.blue, colors, Modifier.fillMaxWidth())
                        TeamCard(teams[1], "Reds", colors.clay, colors, Modifier.fillMaxWidth())
                    } else {
                        Row(horizontalArrangement = Arrangement.spacedBy(Design.md)) {
                            TeamCard(teams[0], "Blues", colors.blue, colors, Modifier.weight(1f))
                            TeamCard(teams[1], "Reds", colors.clay, colors, Modifier.weight(1f))
                        }
                    }
                }
                Button(
                    onClick = { draw++ },
                    modifier = Modifier.fillMaxWidth().heightIn(min = 54.dp),
                    colors = ButtonDefaults.buttonColors(colors.primary, colors.onPrimary),
                    shape = RoundedCornerShape(Design.buttonRadius)
                ) {
                    Icon(painterResource(R.drawable.ic_shuffle), contentDescription = null)
                    Spacer(Modifier.width(Design.sm))
                    Text(if (teams == null) "Try again" else "Shuffle teams", style = Design.body)
                }
            }
        }
    }

    if (showInfo) {
        AlertDialog(
            onDismissRequest = { showInfo = false },
            containerColor = colors.card,
            title = { Text("How teams are built", style = Design.heading, color = colors.ink) },
            text = {
                Text(
                    "Agon balances the teams using player ratings. Shuffle to try another draw with the same eight sample players.",
                    style = Design.body, color = colors.secondary
                )
            },
            confirmButton = {
                TextButton(onClick = { showInfo = false }) { Text("Done", color = colors.blue) }
            }
        )
    }
}

@Composable
private fun TeamCard(team: Team, name: String, accent: Color, colors: Palette, modifier: Modifier) {
    Column(
        modifier.background(colors.card, RoundedCornerShape(Design.cardRadius)).padding(Design.lg),
        verticalArrangement = Arrangement.spacedBy(Design.md)
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(12.dp).background(accent, CircleShape))
            Spacer(Modifier.width(Design.sm))
            Text(name, Modifier.semantics { heading() }, style = Design.heading)
        }
        team.ids.forEach { id ->
            HorizontalDivider(color = colors.rule)
            Text(id, Modifier.clearAndSetSemantics { contentDescription = "$name, $id" }, style = Design.body)
        }
        team.average?.let {
            Text("Avg. rating $it", style = Design.caption, color = colors.secondary)
        }
    }
}
