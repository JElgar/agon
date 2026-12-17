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
                VStack(alignment: .leading, spacing: Design.lg) { content() }
                    .frame(maxWidth: Design.contentWidth, alignment: .leading)
                    .padding(Design.lg)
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
                HStack(spacing: Design.md) {
                    avatar(home)
                    VStack(alignment: .leading) {
                        Text(home.name).font(Design.title).accessibilityAddTraits(.isHeader)
                        Text("@\(home.handle)").foregroundStyle(colors.secondary)
                    }
                }
            }
            banner(home, profile: profile)
            if profile && !home.sports.isEmpty {
                heading("Your sports")
                VStack(spacing: Design.md) {
                    ForEach(home.sports, id: \.sport) { sport in
                        layout {
                            Text(sport.sport).font(Design.heading)
                                .frame(maxWidth: .infinity, alignment: .leading)
                            Text("\(sport.stats.played) played · \(sport.stats.won) wins")
                                .foregroundStyle(colors.secondary)
                        }
                    }
                }
                .card(colors.card)
            } else if !profile && !home.upcoming.isEmpty {
                heading("Coming up")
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
            if home.activity.isEmpty {
                ContentUnavailableView {
                    Label("Your feed is empty", systemImage: "sportscourt")
                } description: {
                    Text("Matches you play and the people you follow show up here.")
                } actions: {
                    Button("Create a match") { tab = .create }.buttonStyle(.borderedProminent)
                }
            } else {
                heading(profile ? "Your matches" : "Recent results")
                ForEach(home.activity) { match in
                    Button { selectedMatch = match } label: { resultCard(match) }
                        .buttonStyle(.plain)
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

    private func avatar(_ home: HomeSnapshot) -> some View {
        Text(home.initials).font(Design.heading).foregroundStyle(colors.onPrimary)
            .padding(Design.md).background(colors.primary, in: Circle()).accessibilityHidden(true)
    }

    private func banner(_ home: HomeSnapshot, profile: Bool) -> some View {
        VStack(alignment: .leading, spacing: Design.lg) {
            if !profile {
                Button { tab = .profile } label: {
                    HStack(spacing: Design.md) {
                        avatar(home)
                        VStack(alignment: .leading, spacing: Design.xs) {
                            Text(home.name).font(Design.heading)
                            Text("Your season so far").foregroundStyle(colors.secondary)
                        }
                        Spacer()
                        Image(systemName: "chevron.right").foregroundStyle(colors.blue)
                    }
                }.buttonStyle(.plain).accessibilityHint("Opens your profile")
            }
            layout {
                metric(String(home.overall.played), "Matches")
                metric(String(home.overall.won), "Wins")
                metric(home.overall.winPercent.map { "\($0)%" } ?? "–", "Win rate")
            }
            if !profile && !home.sports.isEmpty {
                let sports = Array(home.sports.enumerated())
                GeometryReader { proxy in
                    HStack(spacing: 0) {
                        ForEach(sports, id: \.offset) { i, sport in
                            (i.isMultiple(of: 2) ? colors.blue : colors.clay)
                                .frame(width: proxy.size.width * CGFloat(sport.stats.played) / CGFloat(max(home.overall.played, 1)))
                        }
                    }
                }.frame(height: Design.sm).clipShape(Capsule()).accessibilityHidden(true)
                layout {
                    ForEach(sports, id: \.offset) { i, sport in
                        HStack(spacing: Design.sm) {
                            Circle().fill(i.isMultiple(of: 2) ? colors.blue : colors.clay)
                                .frame(width: Design.sm, height: Design.sm)
                            Text("\(sport.sport) \(sport.stats.played)").font(Design.caption)
                        }
                    }
                }
            }
        }.card(colors.blueTint)
    }

    private func metric(_ value: String, _ label: String) -> some View {
        VStack(alignment: .leading, spacing: Design.xs) {
            Text(value).font(Design.title).foregroundStyle(colors.blue)
            Text(label).font(Design.caption)
        }.frame(maxWidth: .infinity, alignment: .leading).accessibilityElement(children: .combine)
    }

    private func upcomingCard(_ match: MatchPreview) -> some View {
        HStack(spacing: Design.md) {
            VStack(spacing: Design.xs) {
                Text(match.date, format: .dateTime.weekday(.abbreviated)).font(Design.caption)
                Text(match.date, format: .dateTime.day()).font(Design.heading)
            }
            .foregroundStyle(colors.blue).padding(Design.md)
            .background(colors.blueTint, in: RoundedRectangle(cornerRadius: Design.buttonRadius))
            VStack(alignment: .leading, spacing: Design.xs) {
                Text(match.name).font(Design.heading)
                Text("\(match.date.formatted(date: .omitted, time: .shortened)) · \(match.location)")
                    .foregroundStyle(colors.secondary)
                Text("\(match.rsvp) · \(match.totalPlayerCount) going").foregroundStyle(colors.blue)
            }.font(Design.caption)
        }.card(colors.card)
    }

    private func resultCard(_ match: MatchPreview) -> some View {
        VStack(alignment: .leading, spacing: Design.sm) {
            HStack {
                Text(match.sport)
                Spacer()
                Text(match.date, format: .dateTime.day().month(.abbreviated))
            }.font(Design.caption).foregroundStyle(colors.secondary)
            Text(match.name).font(Design.heading)
            if let result = match.result {
                Divider()
                score(result.home, result.homeScore, colors.blue)
                score(result.away, result.awayScore, colors.clay)
            }
        }.card(colors.card)
    }

    private func score(_ name: String, _ points: UInt32, _ color: Color) -> some View {
        HStack {
            Circle().fill(color).frame(width: Design.teamDot, height: Design.teamDot)
            Text(name)
            Spacer()
            Text(String(points)).font(Design.heading)
        }.accessibilityElement(children: .combine)
    }

    private func matchSheet(_ match: MatchPreview) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Design.lg) {
                heading("Match preview")
                resultCard(match)
                Label(match.location, systemImage: "mappin.and.ellipse")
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
                    tile("Match", "Build two balanced football teams", "sportscourt.fill")
                }.accessibilityLabel("Match")
                NavigationLink {
                    tournament
                } label: {
                    tile("Tournament", "Explore knockout and league formats", "trophy.fill")
                }.accessibilityLabel("Tournament")
            }.buttonStyle(.plain)
        }
    }

    private func tile(_ name: String, _ detail: String, _ icon: String) -> some View {
        VStack(alignment: .leading, spacing: Design.md) {
            Image(systemName: icon).foregroundStyle(colors.blue).padding(Design.md)
                .background(colors.blueTint, in: Circle())
            Text(name).font(Design.heading)
            Text(detail).font(Design.caption).foregroundStyle(colors.secondary)
        }.card(colors.card)
    }

    private var tournament: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Design.lg) {
                Text("Tournament formats").font(Design.title).accessibilityAddTraits(.isHeader)
                tile("Knockout", "Winners advance until the final.", "trophy.fill")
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
    func card(_ color: Color) -> some View {
        frame(maxWidth: .infinity, alignment: .leading).padding(Design.lg)
            .background(color, in: RoundedRectangle(cornerRadius: Design.cardRadius))
    }
}
