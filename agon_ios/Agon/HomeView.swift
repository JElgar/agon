import SwiftUI

private enum HomeTab { case feed, create, profile }
private enum PreviewMode: String, CaseIterable {
    case sample = "Sample season", empty = "Empty season", loading = "Loading", offline = "Offline"
}

struct HomeView: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var size
    @State private var tab: HomeTab = .feed
    @State private var mode: PreviewMode = .sample
    @State private var snapshot: HomeSnapshot?
    @State private var failed = false
    @State private var selectedMatch: MatchPreview?

    private var colors: Palette { scheme == .dark ? Design.dark : Design.light }
    private var layout: AnyLayout {
        size.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: Design.md))
            : AnyLayout(HStackLayout(spacing: Design.md))
    }

    var body: some View {
        TabView(selection: $tab) {
            page { season(profile: false) }
                .tabItem { Label("Feed", systemImage: "house.fill") }.tag(HomeTab.feed)
            page { create }
                .tabItem { Label("Create", systemImage: "plus.circle.fill") }.tag(HomeTab.create)
            page { season(profile: true) }
                .tabItem { Label("Profile", systemImage: "person.fill") }.tag(HomeTab.profile)
        }
        .tint(colors.blue)
        .task(id: mode) { loadSample() }
        .sheet(item: $selectedMatch) { match in
            matchSheet(match)
        }
    }

    private func loadSample() {
        snapshot = nil
        failed = mode == .offline
        guard mode == .sample || mode == .empty else { return }
        do {
            snapshot = try sampleHome(nowSeconds: Int64(Date().timeIntervalSince1970), empty: mode == .empty)
        } catch {
            failed = true
        }
    }

    private func page<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: Design.xl) { content() }
                    .frame(maxWidth: Design.contentWidth, alignment: .leading)
                    .padding(.horizontal, Design.lg)
                    .padding(.vertical, Design.pageInset)
                    .frame(maxWidth: .infinity)
            }
            .background(colors.canvas)
            .font(Design.body)
            .foregroundStyle(colors.ink)
            .navigationBarTitleDisplayMode(.inline)
            .toolbarBackground(colors.canvas, for: .navigationBar)
            .toolbarBackground(colors.card, for: .tabBar)
            .toolbarBackground(.visible, for: .tabBar)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    HStack(spacing: Design.sm) {
                        Circle().strokeBorder(colors.blue, lineWidth: Design.ringStroke)
                            .frame(width: Design.brandRing, height: Design.brandRing)
                        Text("Agon").font(Design.brand)
                    }
                    .accessibilityElement(children: .combine)
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        Picker("Preview data", selection: $mode) {
                            ForEach(PreviewMode.allCases, id: \.self) { Text($0.rawValue) }
                        }
                    } label: {
                        Label("Preview data", systemImage: "ellipsis.circle")
                    }
                }
            }
        }
    }

    @ViewBuilder private func season(profile: Bool) -> some View {
        if let home = snapshot {
            if profile {
                Text("Profile").font(Design.title).accessibilityAddTraits(.isHeader)
                HStack(spacing: Design.lg) {
                    avatar(home, profile: true)
                    VStack(alignment: .leading) {
                        Text(home.name).font(Design.profileName).accessibilityAddTraits(.isHeader)
                        Text("@\(home.handle)").font(Design.detail).foregroundStyle(colors.secondary)
                    }
                }
            }
            banner(home, profile: profile)
            if profile && !home.sports.isEmpty {
                VStack(alignment: .leading, spacing: Design.md) {
                    heading("Your sports")
                    sportList(home)
                }
            } else if !profile && !home.upcoming.isEmpty {
                VStack(alignment: .leading, spacing: Design.md) {
                    HStack(spacing: Design.xs) {
                        heading("Coming up")
                        Text(String(home.upcoming.count)).font(Design.body).foregroundStyle(colors.secondary)
                    }
                    ScrollView(.horizontal) {
                        HStack(spacing: Design.md) {
                            ForEach(home.upcoming) { match in
                                Button { selectedMatch = match } label: {
                                    upcomingCard(match).frame(width: Design.upcomingWidth)
                                }
                                .buttonStyle(.plain)
                            }
                        }.scrollTargetLayout()
                    }
                    .scrollIndicators(.hidden)
                    .scrollTargetBehavior(.viewAligned)
                }
            }
            if home.activity.isEmpty {
                ContentUnavailableView {
                    Label("Your feed is empty", systemImage: "sportscourt")
                } description: {
                    Text("Matches you play and the people you follow show up here.")
                } actions: {
                    Button("Create a match") { tab = .create }.buttonStyle(.borderedProminent)
                }
            } else {
                VStack(alignment: .leading, spacing: Design.md) {
                    if profile { heading("Your matches") }
                    ForEach(Array(home.activity.enumerated()), id: \.element.id) { index, match in
                        if !profile && (index == 0 || !Calendar.current.isDate(
                            home.activity[index - 1].date, inSameDayAs: match.date
                        )) {
                            heading(Calendar.current.isDateInToday(match.date)
                                    ? "Today" : match.date.formatted(.dateTime.month(.wide).day()))
                        }
                        Button { selectedMatch = match } label: { resultCard(match) }
                            .buttonStyle(.plain)
                    }
                }
            }
        } else if failed {
            ContentUnavailableView {
                Label("Couldn’t load your season", systemImage: "wifi.exclamationmark")
            } description: {
                Text("Try loading the sample season again.")
            } actions: {
                Button("Retry") {
                    if mode == .sample { loadSample() } else { mode = .sample }
                }.buttonStyle(.borderedProminent)
            }
        } else {
            ProgressView("Loading your season").frame(maxWidth: .infinity).padding(Design.xl)
        }
    }

    private func heading(_ text: String) -> some View {
        Text(text).font(Design.heading).accessibilityAddTraits(.isHeader)
    }

    private func avatar(_ home: HomeSnapshot, profile: Bool = false) -> some View {
        let diameter = profile ? Design.profileAvatar : Design.feedAvatar
        return Text(home.initials).font(profile ? Design.profileName : Design.caption)
            .lineLimit(1).minimumScaleFactor(0.5)
            .frame(width: diameter, height: diameter)
            .foregroundStyle(colors.blue)
            .background(profile ? colors.blueTint : colors.card, in: Circle())
            .overlay(Circle().strokeBorder(colors.blue, lineWidth: profile ? Design.border * 2 : 0))
            .accessibilityHidden(true)
    }

    private func sportList(_ home: HomeSnapshot) -> some View {
        VStack(spacing: Design.lg) {
            ForEach(home.sports, id: \.sport) { sport in
                if sport.sport != home.sports.first?.sport { Divider() }
                HStack(spacing: Design.md) {
                    sportIcon(sport.sport)
                    VStack(alignment: .leading, spacing: Design.xs) {
                        Text(sport.sport).font(Design.matchTitle)
                        if let rate = sport.stats.winPercent {
                            Text("\(sport.stats.played) matches · \(rate)% won")
                                .font(Design.detail).foregroundStyle(colors.secondary)
                            ProgressView(value: Double(rate), total: 100)
                                .tint(colors.blue).accessibilityHidden(true)
                        }
                    }
                }
            }
        }.card(colors)
    }

    private func banner(_ home: HomeSnapshot, profile: Bool) -> some View {
        VStack(alignment: .leading, spacing: Design.lg) {
            if !profile {
                Button { tab = .profile } label: {
                    HStack(spacing: Design.md) {
                        avatar(home)
                        VStack(alignment: .leading, spacing: Design.xs) {
                            Text("Morning, \(String(home.name.prefix { !$0.isWhitespace }))").font(Design.greeting)
                            Text("Your season so far").font(Design.detail).foregroundStyle(colors.bannerText)
                        }
                        Spacer()
                        Image(systemName: "chevron.right")
                    }
                }.buttonStyle(.plain).accessibilityHint("Opens your profile")
            }
            layout {
                metric(String(home.overall.played), profile ? "Matches" : "Matches played")
                metric(String(home.overall.won), "Wins")
                metric(home.overall.winPercent.map { "\($0)%" } ?? "–", "Win rate")
            }
            if !profile && home.sports.count > 1 { breakdown(home) }
        }.card(colors, banner: true)
    }

    private func breakdown(_ home: HomeSnapshot) -> some View {
        let sports = Array(home.sports.enumerated())
        let gap = Design.xs / 2
        return VStack(alignment: .leading, spacing: Design.sm) {
            GeometryReader { proxy in
                let available = max(0, proxy.size.width - gap * CGFloat(sports.count - 1))
                HStack(spacing: gap) {
                    ForEach(sports, id: \.offset) { i, sport in
                        Capsule().fill(i.isMultiple(of: 2) ? colors.blue : colors.bannerAccent)
                            .frame(width: available * CGFloat(sport.stats.played) / CGFloat(max(home.overall.played, 1)))
                    }
                }
            }.frame(height: Design.sm).accessibilityHidden(true)
            layout {
                ForEach(sports, id: \.offset) { i, sport in
                    HStack(spacing: Design.xs) {
                        Circle().fill(i.isMultiple(of: 2) ? colors.blue : colors.bannerAccent)
                            .frame(width: Design.sm, height: Design.sm)
                        Text("\(sport.sport) \(sport.stats.played)").font(Design.detail)
                            .foregroundStyle(colors.bannerText)
                    }
                }
            }
        }
    }

    private func metric(_ value: String, _ label: String) -> some View {
        VStack(alignment: .leading, spacing: Design.xs) {
            Text(value).font(Design.metric)
            Text(label).font(Design.caption).foregroundStyle(colors.bannerText)
        }.frame(maxWidth: .infinity, alignment: .leading).accessibilityElement(children: .combine)
    }

    private func upcomingCard(_ match: MatchPreview) -> some View {
        layout {
            VStack(spacing: 0) {
                Text(match.date, format: .dateTime.weekday(.abbreviated))
                    .textCase(.uppercase).font(Design.badge).foregroundStyle(colors.blue)
                Text(match.date, format: .dateTime.day()).font(Design.title)
            }
            .frame(minWidth: Design.dateBadge, minHeight: Design.dateBadge)
            .background(colors.blueTint, in: RoundedRectangle(cornerRadius: Design.buttonRadius))
            VStack(alignment: .leading, spacing: Design.xs) {
                Text(match.name).font(Design.matchTitle)
                Text("\(match.date.formatted(date: .omitted, time: .shortened)) · \(match.location)")
                    .font(Design.detail).foregroundStyle(colors.secondary)
                    .lineLimit(size.isAccessibilitySize ? nil : 1)
                Text("\(match.totalPlayerCount) going").font(Design.caption).foregroundStyle(colors.secondary)
            }.frame(maxWidth: .infinity, alignment: .leading)
            Text(match.attendance == .going ? "✓ Going" : match.rsvp)
                .font(Design.badge).padding(.horizontal, Design.md).padding(.vertical, Design.sm)
                .foregroundStyle(match.attendance == .going ? colors.success : colors.blue)
                .background(match.attendance == .going ? colors.successTint : colors.blueTint, in: Capsule())
                .fixedSize(horizontal: !size.isAccessibilitySize, vertical: true)
        }.card(colors)
    }

    private func iconBadge(_ icon: String) -> some View {
        Image(systemName: icon).font(Design.heading).foregroundStyle(colors.blue)
            .frame(width: Design.iconBadge, height: Design.iconBadge)
            .background(colors.blueTint, in: Circle()).accessibilityHidden(true)
    }

    private func sportIcon(_ sport: String) -> some View {
        iconBadge(sport == "Football" ? "soccerball" : sport == "Tennis" ? "tennisball" : "sportscourt")
    }

    private func resultCard(_ match: MatchPreview) -> some View {
        VStack(alignment: .leading, spacing: Design.sm) {
            HStack(spacing: Design.md) {
                sportIcon(match.sport)
                VStack(alignment: .leading, spacing: Design.xs) {
                    Text(match.name).font(Design.matchTitle)
                    Text("\(match.sport) · \(match.date.formatted(.dateTime.weekday().month().day()))")
                        .foregroundStyle(colors.secondary)
                    Text(match.location).foregroundStyle(colors.secondary)
                }.font(Design.caption)
            }
            if let result = match.result {
                Text("Full time").font(Design.caption).foregroundStyle(colors.secondary)
                    .frame(maxWidth: .infinity, alignment: .trailing)
                score(result.home, result.homeScore, colors.blue, muted: result.homeScore < result.awayScore)
                score(result.away, result.awayScore, colors.clay, muted: result.awayScore < result.homeScore)
            }
        }.card(colors)
    }

    private func score(_ name: String, _ points: UInt32, _ color: Color, muted: Bool) -> some View {
        HStack {
            RoundedRectangle(cornerRadius: Design.xs).fill(color)
                .frame(width: Design.teamDot, height: Design.teamDot)
            Text(name).font(muted ? Design.body : Design.matchTitle)
            Spacer()
            Text(String(points)).font(Design.metric)
        }.foregroundStyle(muted ? colors.secondary : colors.ink).accessibilityElement(children: .combine)
    }

    private func matchSheet(_ match: MatchPreview) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Design.lg) {
                heading("Match preview")
                resultCard(match)
                Label(match.date.formatted(date: .abbreviated, time: .shortened), systemImage: "calendar")
                Text("\(match.totalPlayerCount) players")
                Button("Done") { selectedMatch = nil }.buttonStyle(.borderedProminent)
            }.padding(Design.xl)
        }
        .font(Design.body).foregroundStyle(colors.ink)
        .presentationBackground(colors.canvas).presentationDetents([.medium, .large])
    }

    private var create: some View {
        Group {
            Text("What are you creating?").font(Design.title).accessibilityAddTraits(.isHeader)
            layout {
                NavigationLink {
                    TeamBuilder().toolbar(.hidden, for: .tabBar)
                } label: {
                    tile("Match", "Build two balanced football teams", "sportscourt")
                }.accessibilityLabel("Match")
                NavigationLink {
                    tournament
                } label: {
                    tile("Tournament", "Knockout or league, with teams or players", "trophy")
                }.accessibilityLabel("Tournament")
            }.buttonStyle(.plain).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func tile(_ name: String, _ detail: String, _ icon: String) -> some View {
        VStack(alignment: .leading, spacing: Design.md) {
            iconBadge(icon)
            Text(name).font(Design.tileTitle)
            Text(detail).font(Design.caption).foregroundStyle(colors.secondary)
        }.frame(maxHeight: .infinity, alignment: .topLeading).card(colors)
    }

    private var tournament: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Design.lg) {
                Text("Tournament formats").font(Design.title).accessibilityAddTraits(.isHeader)
                tile("Knockout", "Winners advance until the final.", "trophy")
                tile("League", "Each team plays every other team.", "list.number")
                Text("Tournament creation is coming soon.").foregroundStyle(colors.secondary)
            }.padding(Design.lg)
        }.font(Design.body).foregroundStyle(colors.ink).background(colors.canvas)
    }
}

extension MatchPreview: Identifiable {
    var date: Date { Date(timeIntervalSince1970: TimeInterval(startsAt)) }

    var rsvp: String {
        switch attendance {
        case .going: "Going"
        case .invited: "Invited"
        case .canJoin: "Open"
        case nil: "Scheduled"
        }
    }
}

private extension View {
    func card(_ colors: Palette, banner: Bool = false) -> some View {
        let shape = RoundedRectangle(cornerRadius: Design.cardRadius)
        return frame(maxWidth: .infinity, alignment: .leading).padding(Design.lg)
            .background(banner ? colors.blueTint : colors.card, in: shape)
            .overlay(shape.strokeBorder(banner ? colors.bannerBorder : colors.rule, lineWidth: Design.border))
    }
}
