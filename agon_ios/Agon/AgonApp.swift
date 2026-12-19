import Accessibility
import SwiftUI

@main
struct AgonApp: App {
    var body: some Scene {
        WindowGroup {
            NavigationStack { TeamBuilder() }
        }
    }
}

private struct SamplePlayer: Decodable {
    let id: String
    let rating: Int32
    let confidence: UInt32
    let matches: UInt32

    var player: Player {
        Player(id: id, rating: rating, confidence: confidence, matches: matches)
    }
}

struct TeamBuilder: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var draw: UInt64 = 1
    @State private var teams: [Team] = []
    @State private var failed = false
    @State private var showInfo = false
    private var colors: Palette { scheme == .dark ? Design.dark : Design.light }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Design.lg) {
                VStack(alignment: .leading, spacing: Design.xs) {
                    Text("Team builder")
                        .font(Design.title)
                        .accessibilityAddTraits(.isHeader)
                    Text("Football  ·  4 v 4  ·  Draw \(draw)")
                        .foregroundStyle(colors.secondary)
                }
                if failed {
                    ContentUnavailableView("Couldn’t build teams", systemImage: "person.2.slash")
                } else if teams.count == 2 {
                    Pitch(teams: teams, colors: colors)
                        .aspectRatio(2.25, contentMode: .fit)
                        .accessibilityHidden(true)
                    let layout = typeSize.isAccessibilitySize
                        ? AnyLayout(VStackLayout(spacing: Design.md))
                        : AnyLayout(HStackLayout(alignment: .top, spacing: Design.md))
                    layout {
                        teamCard(teams[0], name: "Blues", accent: colors.blue)
                        teamCard(teams[1], name: "Reds", accent: colors.clay)
                    }
                }
                Button(action: { build(draw + 1) }) {
                    Label(failed ? "Try again" : "Shuffle teams", systemImage: "shuffle")
                        .frame(maxWidth: .infinity, minHeight: 34)
                        .font(Design.body)
                }
                .controlSize(.large)
                .buttonStyle(.borderedProminent)
                .buttonBorderShape(.roundedRectangle(radius: Design.buttonRadius))
                .tint(colors.primary)
                .foregroundStyle(colors.onPrimary)
                .accessibilityIdentifier("shuffle")
            }
            .frame(maxWidth: Design.contentWidth)
            .padding(Design.lg)
            .frame(maxWidth: .infinity)
        }
        .font(Design.body)
        .foregroundStyle(colors.ink)
        .background(colors.canvas)
        .navigationBarTitleDisplayMode(.inline)
        .toolbarBackground(colors.canvas, for: .navigationBar)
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
                Button("How teams are built", systemImage: "info.circle") { showInfo = true }
                    .tint(colors.blue)
            }
        }
        .alert("How teams are built", isPresented: $showInfo) {
            Button("Done", role: .cancel) {}
        } message: {
            Text("Agon balances the teams using player ratings. Shuffle to try another draw with the same eight sample players.")
        }
        .onAppear { if teams.isEmpty { build(draw) } }
    }

    private func build(_ seed: UInt64) {
        do {
            guard let url = Bundle.main.url(forResource: "roster", withExtension: "json") else {
                throw CocoaError(.fileNoSuchFile)
            }
            let roster = try JSONDecoder().decode([SamplePlayer].self, from: Data(contentsOf: url))
            guard roster.count == 8 else { throw CocoaError(.fileReadCorruptFile) }
            teams = try autoAssign(players: roster.map(\.player), seed: seed)
            draw = seed
            failed = false
            if seed > 1 { AccessibilityNotification.Announcement("Draw \(seed) ready").post() }
        } catch {
            failed = true
        }
    }

    private func teamCard(_ team: Team, name: String, accent: Color) -> some View {
        VStack(alignment: .leading, spacing: Design.md) {
            HStack(spacing: Design.sm) {
                Circle().fill(accent).frame(width: Design.teamDot, height: Design.teamDot)
                Text(name).font(Design.heading).accessibilityAddTraits(.isHeader)
            }
            ForEach(team.ids, id: \.self) { id in
                Rectangle().fill(colors.rule).frame(height: 1)
                Text(id)
                    .accessibilityLabel("\(name), \(id)")
            }
            if let average = team.average {
                Text("Avg. rating \(String(average))")
                    .font(Design.caption)
                    .foregroundStyle(colors.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(Design.lg)
        .background(colors.card, in: RoundedRectangle(cornerRadius: Design.cardRadius))
    }
}
