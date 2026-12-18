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
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.agon.core.*
import java.time.Instant
import java.time.LocalDate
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
                        .verticalScroll(rememberScrollState()).padding(horizontal = Design.lg, vertical = Design.pageInset),
                    verticalArrangement = Arrangement.spacedBy(Design.xl)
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
    colors: Palette, modifier: Modifier = Modifier, banner: Boolean = false,
    gap: Dp = Design.md, content: @Composable ColumnScope.() -> Unit
) {
    val shape = MaterialTheme.shapes.large
    Column(
        modifier.fillMaxWidth().background(if (banner) colors.blueTint else colors.card, shape)
            .border(Design.border, if (banner) colors.bannerBorder else colors.rule, shape)
            .padding(Design.lg),
        verticalArrangement = Arrangement.spacedBy(gap), content = content
    )
}

@Composable
private fun Season(
    home: HomeSnapshot, profile: Boolean, colors: Palette, navigate: (Page) -> Unit, open: (MatchPreview) -> Unit
) {
    if (profile) {
        Text("Profile", Modifier.semantics { heading() }, style = Design.title)
        Identity(home, true, colors)
    }
    Panel(colors, banner = true, gap = Design.lg) {
        if (!profile) Identity(home, false, colors, Modifier.clickable { navigate(Page.Profile) })
        val stats = home.overall
        val metrics = listOf(
            (if (profile) "Matches" else "Matches played") to stats.played.toString(),
            "Wins" to stats.won.toString(), "Win rate" to (stats.winPercent?.let { "$it%" } ?: "–")
        )
        if (LocalDensity.current.fontScale > 1.3f) {
            metrics.forEach { (label, value) -> Metric(label, value, colors, Modifier) }
        } else Row(horizontalArrangement = Arrangement.spacedBy(Design.sm)) {
            metrics.forEach { (label, value) -> Metric(label, value, colors, Modifier.weight(1f)) }
        }
        if (!profile && home.sports.size > 1) Breakdown(home, colors)
    }
    if (profile && home.sports.isNotEmpty()) {
        Column(verticalArrangement = Arrangement.spacedBy(Design.md)) {
            Heading("Your sports")
            Panel(colors, gap = Design.lg) {
                home.sports.forEachIndexed { index, sport ->
                    if (index > 0) HorizontalDivider(color = colors.rule)
                    Row(verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(Design.md)) {
                        SportIcon(sport.sport, colors)
                        Column(verticalArrangement = Arrangement.spacedBy(Design.xs)) {
                            Text(sport.sport, style = Design.matchTitle)
                            val rate = sport.stats.winPercent
                            if (rate != null) {
                                Text("${sport.stats.played} matches · $rate% won",
                                    style = Design.detail, color = colors.secondary)
                                LinearProgressIndicator(
                                    progress = { rate.toFloat() / 100 },
                                    modifier = Modifier.fillMaxWidth().clearAndSetSemantics { },
                                    color = colors.blue, trackColor = colors.rule
                                )
                            }
                        }
                    }
                }
            }
        }
    } else if (!profile && home.upcoming.isNotEmpty()) {
        Column(verticalArrangement = Arrangement.spacedBy(Design.md)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Design.xs)) {
                Heading("Coming up")
                Text(home.upcoming.size.toString(), style = Design.body, color = colors.secondary)
            }
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(Design.md)) {
                home.upcoming.forEach { match -> Upcoming(match, colors) { open(match) } }
            }
        }
    }
    if (home.activity.isEmpty()) {
        Heading("Your feed is empty")
        Text("Matches you play and the people you follow show up here.", color = colors.secondary)
        Button(onClick = { navigate(Page.Create) }) { Text("Create a match") }
    } else {
        Column(verticalArrangement = Arrangement.spacedBy(Design.md)) {
            if (profile) Heading("Your matches")
            home.activity.forEachIndexed { index, match ->
                if (!profile && home.activity.getOrNull(index - 1)?.date != match.date) {
                    Heading(if (match.date == LocalDate.now()) "Today" else match.time("MMMM d"))
                }
                ResultCard(match, colors, Modifier.clickable { open(match) })
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Breakdown(home: HomeSnapshot, colors: Palette) {
    fun accent(index: Int) = if (index % 2 == 0) colors.blue else colors.bannerAccent
    Column(verticalArrangement = Arrangement.spacedBy(Design.sm)) {
        Row(Modifier.fillMaxWidth().height(Design.sm), horizontalArrangement = Arrangement.spacedBy(Design.xs / 2)) {
            home.sports.forEachIndexed { i, sport ->
                Box(Modifier.weight(sport.stats.played.toFloat()).fillMaxHeight().background(accent(i), CircleShape))
            }
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(Design.lg)) {
            home.sports.forEachIndexed { i, sport ->
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Design.xs)) {
                    Box(Modifier.size(Design.sm).background(accent(i), CircleShape))
                    Text("${sport.sport} ${sport.stats.played}", style = Design.detail, color = colors.bannerText)
                }
            }
        }
    }
}

@Composable
private fun Identity(home: HomeSnapshot, profile: Boolean, colors: Palette, modifier: Modifier = Modifier) {
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Design.md)) {
        val diameter = if (profile) Design.profileAvatar else Design.feedAvatar
        val ring = if (profile) Modifier.border(Design.border * 2, colors.blue, CircleShape) else Modifier
        Box(ring.size(diameter).background(if (profile) colors.blueTint else colors.card, CircleShape)
            .clearAndSetSemantics { }, contentAlignment = Alignment.Center) {
            Text(home.initials, color = colors.blue, style = if (profile) Design.profileName else Design.caption,
                maxLines = 1)
        }
        Column(Modifier.weight(1f)) {
            Text(if (profile) home.name else "Morning, ${home.name.substringBefore(' ')}",
                style = if (profile) Design.profileName else Design.greeting)
            Text(if (profile) "@${home.handle}" else "Your season so far", style = Design.detail,
                color = if (profile) colors.secondary else colors.bannerText)
        }
        if (!profile) Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null)
    }
}

@Composable
private fun Metric(label: String, value: String, colors: Palette, modifier: Modifier) {
    Column(modifier.semantics(mergeDescendants = true) {}, verticalArrangement = Arrangement.spacedBy(Design.xs)) {
        Text(value, style = Design.metric, color = colors.ink)
        Text(label, style = Design.caption, color = colors.bannerText)
    }
}

private val MatchPreview.date: LocalDate
    get() = Instant.ofEpochSecond(startsAt).atZone(ZoneId.systemDefault()).toLocalDate()

private fun MatchPreview.time(pattern: String) =
    DateTimeFormatter.ofPattern(pattern).withZone(ZoneId.systemDefault()).format(Instant.ofEpochSecond(startsAt))

@Composable
private fun Upcoming(match: MatchPreview, colors: Palette, open: () -> Unit) {
    val large = LocalDensity.current.fontScale > 1.3f
    val going = match.attendance == Attendance.GOING
    val rsvp = when (match.attendance) {
        Attendance.GOING -> "✓ Going"
        Attendance.INVITED -> "Invited"
        Attendance.CAN_JOIN -> "Open"
        null -> "Scheduled"
    }
    val badge: @Composable () -> Unit = {
        Text(rsvp, Modifier.background(if (going) colors.successTint else colors.blueTint, CircleShape)
            .padding(horizontal = Design.md, vertical = Design.sm),
            style = Design.badge, color = if (going) colors.success else colors.blue)
    }
    Panel(colors, Modifier.width(Design.upcomingWidth).clickable(onClick = open)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Design.md)) {
            Column(Modifier.background(colors.blueTint, MaterialTheme.shapes.medium)
                .defaultMinSize(Design.dateBadge, Design.dateBadge).padding(Design.xs),
                verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
                Text(match.time("EEE").uppercase(), style = Design.badge, color = colors.blue)
                Text(match.time("d"), style = Design.title)
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Design.xs)) {
                Text(match.name, style = Design.matchTitle)
                Text("${match.time("HH:mm")} · ${match.location}", style = Design.detail, color = colors.secondary,
                    maxLines = if (large) Int.MAX_VALUE else 1, overflow = TextOverflow.Ellipsis)
                Text("${match.totalPlayerCount} going", style = Design.caption, color = colors.secondary)
            }
            if (!large) badge()
        }
        if (large) badge()
    }
}

@Composable
private fun SportIcon(sport: String, colors: Palette) {
    val icon = when (sport) {
        "Football" -> R.drawable.ic_football
        "Tennis" -> R.drawable.ic_tennis
        else -> R.drawable.ic_match
    }
    BadgeIcon(icon, colors)
}

@Composable
private fun BadgeIcon(icon: Int, colors: Palette) {
    Box(Modifier.size(Design.iconBadge).background(colors.blueTint, CircleShape), contentAlignment = Alignment.Center) {
        Icon(painterResource(icon), null, Modifier.size(Design.iconBadge / 2), tint = colors.blue)
    }
}

@Composable
private fun ResultCard(match: MatchPreview, colors: Palette, modifier: Modifier = Modifier) {
    Panel(colors, modifier, gap = Design.sm) {
        Row(horizontalArrangement = Arrangement.spacedBy(Design.md), verticalAlignment = Alignment.CenterVertically) {
            SportIcon(match.sport, colors)
            Column {
                Text(match.name, style = Design.matchTitle)
                Text("${match.sport} · ${match.time("EEE, MMM d")}", style = Design.caption, color = colors.secondary)
                Text(match.location, style = Design.caption, color = colors.secondary)
            }
        }
        match.result?.let { result ->
            Text("Full time", Modifier.align(Alignment.End), style = Design.caption, color = colors.secondary)
            Score(result.home, result.homeScore, colors.blue, result.homeScore < result.awayScore, colors)
            Score(result.away, result.awayScore, colors.clay, result.awayScore < result.homeScore, colors)
        }
    }
}

@Composable
private fun Score(name: String, points: UInt, accent: Color, muted: Boolean, colors: Palette) {
    Row(Modifier.semantics(mergeDescendants = true) {}, verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Design.sm)) {
        val ink = if (muted) colors.secondary else colors.ink
        Box(Modifier.size(Design.teamDot).background(accent, MaterialTheme.shapes.extraSmall))
        Text(name, Modifier.weight(1f), style = if (muted) Design.body else Design.matchTitle, color = ink)
        Text(points.toString(), style = Design.metric, color = ink)
    }
}

@Composable
private fun CreatePage(colors: Palette, navigate: (Page) -> Unit) {
    Text("What are you creating?", Modifier.semantics { heading() }, style = Design.title)
    val tiles: @Composable (Modifier) -> Unit = { modifier ->
        Tile("Match", "Build two balanced football teams", R.drawable.ic_match,
            colors, modifier.clickable { navigate(Page.Match) })
        Tile("Tournament", "Knockout or league, with teams or players", R.drawable.ic_trophy,
            colors, modifier.clickable { navigate(Page.Tournament) })
    }
    val label = rememberTextMeasurer().measure("Tournament", style = Design.tileTitle)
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
private fun Tile(label: String, detail: String, icon: Int, colors: Palette, modifier: Modifier = Modifier) {
    Panel(colors, modifier) {
        BadgeIcon(icon, colors)
        Text(label, style = Design.tileTitle)
        Text(detail, style = Design.caption, color = colors.secondary)
    }
}

@Composable
private fun TournamentInfo(colors: Palette) {
    Text("Tournament formats", Modifier.semantics { heading() }, style = Design.title)
    Tile("Knockout", "Winners advance until the final.", R.drawable.ic_trophy, colors)
    Tile("League", "Each team plays every other team.", R.drawable.ic_match, colors)
    Text("Tournament creation is coming soon.", color = colors.secondary)
}
