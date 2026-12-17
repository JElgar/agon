package app.agon

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import app.agon.core.*
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

private enum class Page { Feed, Create, Profile, Match, Tournament }
private enum class PreviewMode(val label: String) {
    Sample("Sample season"), Empty("Empty season"), Loading("Loading"), Offline("Offline")
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen(colors: Palette) {
    var page by rememberSaveable { mutableStateOf(Page.Feed) }
    var mode by rememberSaveable { mutableStateOf(PreviewMode.Sample) }
    var attempt by remember { mutableIntStateOf(0) }
    var menu by remember { mutableStateOf(false) }
    var selected by remember { mutableStateOf<MatchPreview?>(null) }
    var home by remember { mutableStateOf<HomeSnapshot?>(null) }
    var failed by remember { mutableStateOf(false) }
    val nested = page == Page.Match || page == Page.Tournament
    val back = { page = if (nested) Page.Create else Page.Feed }
    BackHandler(enabled = page != Page.Feed, onBack = back)

    LaunchedEffect(mode, attempt) {
        home = null
        failed = mode == PreviewMode.Offline
        if (mode == PreviewMode.Sample || mode == PreviewMode.Empty) {
            runCatching { sampleHome(Instant.now().epochSecond, mode == PreviewMode.Empty) }
                .onSuccess { home = it }.onFailure { failed = true }
        }
    }
    if (page == Page.Match) {
        TeamBuilder(colors, back)
        return
    }

    Scaffold(
        containerColor = colors.canvas, contentColor = colors.ink,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(containerColor = colors.canvas),
                navigationIcon = {
                    if (nested) IconButton(onClick = back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
                },
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.size(Design.brandRing).border(Design.ringStroke, colors.blue, CircleShape))
                        Spacer(Modifier.width(Design.sm))
                        Text("Agon", style = Design.brand, color = colors.ink)
                    }
                },
                actions = {
                    if (!nested) Box {
                        IconButton(onClick = { menu = true }) {
                            Icon(Icons.Default.MoreVert, "Preview data", tint = colors.blue)
                        }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            PreviewMode.entries.forEach { option ->
                                DropdownMenuItem(text = { Text(option.label) }, onClick = {
                                    mode = option
                                    menu = false
                                })
                            }
                        }
                    }
                }
            )
        },
        bottomBar = {
            if (!nested) NavigationBar(containerColor = colors.card) {
                val items = NavigationBarItemDefaults.colors(
                    selectedIconColor = colors.blue, selectedTextColor = colors.blue,
                    indicatorColor = colors.blueTint
                )
                NavigationBarItem(colors = items, selected = page == Page.Feed, onClick = { page = Page.Feed },
                    icon = { Icon(Icons.Default.Home, null) }, label = { Text("Feed", style = Design.caption) })
                FilledIconButton(onClick = { page = Page.Create }, modifier = Modifier.size(54.dp)) {
                    Icon(Icons.Default.Add, "Create")
                }
                NavigationBarItem(colors = items, selected = page == Page.Profile, onClick = { page = Page.Profile },
                    icon = { Icon(Icons.Default.Person, null) }, label = { Text("Profile", style = Design.caption) })
            }
        }
    ) { padding ->
        Box(Modifier.fillMaxSize().padding(padding), contentAlignment = Alignment.TopCenter) {
            key(page) {
                Column(
                    Modifier.widthIn(max = Design.contentWidth).fillMaxWidth()
                        .verticalScroll(rememberScrollState()).padding(Design.lg),
                    verticalArrangement = Arrangement.spacedBy(Design.lg)
                ) {
                    val snapshot = home
                    when {
                        page == Page.Create -> CreatePage(colors) { page = it }
                        page == Page.Tournament -> TournamentInfo(colors)
                        failed -> {
                            Heading("Couldn’t load your season")
                            Button(onClick = { mode = PreviewMode.Sample; attempt++ }) { Text("Retry") }
                        }
                        snapshot == null -> {
                            CircularProgressIndicator()
                            Text("Loading your season")
                        }
                        else -> Season(snapshot, page == Page.Profile, colors, { page = it }, { selected = it })
                    }
                }
            }
        }
    }
    selected?.let { match ->
        ModalBottomSheet(onDismissRequest = { selected = null }, containerColor = colors.canvas) {
            Column(
                Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(Design.xl),
                verticalArrangement = Arrangement.spacedBy(Design.lg)
            ) {
                Heading("Match preview")
                ResultCard(match, colors)
                Text(match.location)
                Text(match.time("EEE d MMM · HH:mm"))
                Text("${match.totalPlayerCount} players")
                Button(onClick = { selected = null }) { Text("Done") }
            }
        }
    }
}

@Composable
private fun Heading(label: String) {
    Text(label, Modifier.semantics { heading() }, style = Design.heading)
}

@Composable
private fun Panel(
    color: Color, modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit
) {
    Column(
        modifier.fillMaxWidth().background(color, MaterialTheme.shapes.large).padding(Design.lg),
        verticalArrangement = Arrangement.spacedBy(Design.md), content = content
    )
}

@Composable
private fun Season(
    home: HomeSnapshot, profile: Boolean, colors: Palette, navigate: (Page) -> Unit, open: (MatchPreview) -> Unit
) {
    if (profile) Identity(home, true, colors)
    Panel(colors.blueTint) {
        if (!profile) Identity(home, false, colors, Modifier.clickable { navigate(Page.Profile) })
        val stats = home.overall
        val metrics = listOf(
            "Matches" to stats.played.toString(), "Wins" to stats.won.toString(),
            "Win rate" to (stats.winPercent?.let { "$it%" } ?: "–")
        )
        if (LocalDensity.current.fontScale > 1.3f) {
            metrics.forEach { (label, value) -> Metric(label, value, colors, Modifier) }
        } else Row {
            metrics.forEach { (label, value) -> Metric(label, value, colors, Modifier.weight(1f)) }
        }
        if (!profile && home.sports.isNotEmpty()) {
            Row(Modifier.fillMaxWidth().height(Design.sm)) {
                home.sports.forEachIndexed { i, sport ->
                    Box(Modifier.weight(sport.stats.played.toFloat()).fillMaxHeight()
                        .background(if (i % 2 == 0) colors.blue else colors.clay, CircleShape))
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(Design.md)) {
                home.sports.forEachIndexed { i, sport ->
                    Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(Design.xs)) {
                        Box(Modifier.size(Design.sm).background(if (i % 2 == 0) colors.blue else colors.clay, CircleShape))
                        Text("${sport.sport} ${sport.stats.played}", style = Design.caption)
                    }
                }
            }
        }
    }
    if (profile && home.sports.isNotEmpty()) {
        Heading("Your sports")
        Panel(colors.card) {
            home.sports.forEach { sport ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(sport.sport, Modifier.weight(1f), style = Design.heading)
                    Text("${sport.stats.played} played · ${sport.stats.won} wins",
                        Modifier.weight(1.2f), color = colors.secondary)
                }
            }
        }
    } else if (!profile && home.upcoming.isNotEmpty()) {
        Heading("Coming up")
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(Design.md)) {
            home.upcoming.forEach { match ->
                Panel(colors.card, Modifier.width(Design.upcomingWidth).clickable { open(match) }) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Design.md)) {
                        Column(Modifier.background(colors.blueTint, MaterialTheme.shapes.medium).padding(Design.md),
                            horizontalAlignment = Alignment.CenterHorizontally) {
                            Text(match.time("EEE"), style = Design.caption, color = colors.blue)
                            Text(match.time("d"), style = Design.heading, color = colors.blue)
                        }
                        Column(verticalArrangement = Arrangement.spacedBy(Design.xs)) {
                            Text(match.name, style = Design.heading)
                            Text("${match.time("HH:mm")} · ${match.location}", style = Design.caption, color = colors.secondary)
                            val rsvp = when (match.attendance) {
                                Attendance.GOING -> "Going"
                                Attendance.INVITED -> "Invited"
                                Attendance.CAN_JOIN -> "Open"
                                null -> "Scheduled"
                            }
                            Text("$rsvp · ${match.totalPlayerCount} going", style = Design.caption, color = colors.blue)
                        }
                    }
                }
            }
        }
    }
    if (home.activity.isEmpty()) {
        Heading("Your feed is empty")
        Text("Matches you play and the people you follow show up here.", color = colors.secondary)
        Button(onClick = { navigate(Page.Create) }) { Text("Create a match") }
    } else {
        Heading(if (profile) "Your matches" else "Recent results")
        home.activity.forEach { match ->
            ResultCard(match, colors, Modifier.clickable { open(match) })
        }
    }
}

@Composable
private fun Identity(home: HomeSnapshot, profile: Boolean, colors: Palette, modifier: Modifier = Modifier) {
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Design.md)) {
        Text(home.initials, Modifier.background(colors.primary, CircleShape).padding(Design.md)
            .clearAndSetSemantics { }, color = colors.onPrimary, style = Design.heading)
        Column(Modifier.weight(1f)) {
            Text(home.name, style = if (profile) Design.title else Design.heading)
            Text(if (profile) "@${home.handle}" else "Your season so far", color = colors.secondary)
        }
    }
}

@Composable
private fun Metric(label: String, value: String, colors: Palette, modifier: Modifier) {
    Column(modifier.semantics(mergeDescendants = true) {}) {
        Text(value, style = Design.title, color = colors.blue)
        Text(label, style = Design.caption)
    }
}

private fun MatchPreview.time(pattern: String) =
    DateTimeFormatter.ofPattern(pattern).withZone(ZoneId.systemDefault()).format(Instant.ofEpochSecond(startsAt))

@Composable
private fun ResultCard(match: MatchPreview, colors: Palette, modifier: Modifier = Modifier) {
    Panel(colors.card, modifier) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text(match.sport, style = Design.caption, color = colors.secondary)
            Text(match.time("d MMM"), style = Design.caption, color = colors.secondary)
        }
        Text(match.name, style = Design.heading)
        match.result?.let { result ->
            HorizontalDivider()
            Score(result.home, result.homeScore, colors.blue)
            Score(result.away, result.awayScore, colors.clay)
        }
    }
}

@Composable
private fun Score(name: String, points: UInt, accent: Color) {
    Row(Modifier.semantics(mergeDescendants = true) {}, verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Design.sm)) {
        Box(Modifier.size(Design.teamDot).background(accent, CircleShape))
        Text(name, Modifier.weight(1f))
        Text(points.toString(), style = Design.heading)
    }
}

@Composable
private fun CreatePage(colors: Palette, navigate: (Page) -> Unit) {
    Text("What are you creating?", Modifier.semantics { heading() }, style = Design.title)
    val tiles: @Composable (Modifier) -> Unit = { modifier ->
        Tile("Match", "Build two balanced football teams", Icons.Default.PlayArrow,
            colors, modifier.clickable { navigate(Page.Match) })
        Tile("Tournament", "Explore knockout and league formats", Icons.Default.Star,
            colors, modifier.clickable { navigate(Page.Tournament) })
    }
    val label = rememberTextMeasurer().measure("Tournament", style = Design.heading)
    val tileWidth = with(LocalDensity.current) { label.size.width.toDp() } + Design.lg * 2
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        if (maxWidth < tileWidth * 2 + Design.md) {
            Column(verticalArrangement = Arrangement.spacedBy(Design.md)) { tiles(Modifier) }
        } else {
            Row(Modifier.height(IntrinsicSize.Max), horizontalArrangement = Arrangement.spacedBy(Design.md)) {
                tiles(Modifier.weight(1f).fillMaxHeight())
            }
        }
    }
}

@Composable
private fun Tile(label: String, detail: String, icon: ImageVector, colors: Palette, modifier: Modifier = Modifier) {
    Panel(colors.card, modifier) {
        Icon(icon, null, Modifier.background(colors.blueTint, CircleShape).padding(Design.md), tint = colors.blue)
        Text(label, style = Design.heading)
        Text(detail, style = Design.caption, color = colors.secondary)
    }
}

@Composable
private fun TournamentInfo(colors: Palette) {
    Text("Tournament formats", Modifier.semantics { heading() }, style = Design.title)
    Tile("Knockout", "Winners advance until the final.", Icons.Default.Star, colors)
    Tile("League", "Each team plays every other team.", Icons.AutoMirrored.Filled.List, colors)
    Text("Tournament creation is coming soon.", color = colors.secondary)
}
