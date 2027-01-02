import SwiftUI

/// A decorative four-a-side preview. The cards below carry the accessible roster.
struct Pitch: View {
    let teams: [Team]
    let colors: Palette
    private let positions: [CGPoint] = [
        .init(x: 0.14, y: 0.5), .init(x: 0.28, y: 0.25),
        .init(x: 0.28, y: 0.75), .init(x: 0.4, y: 0.5)
    ]

    var body: some View {
        GeometryReader { proxy in
            let w = proxy.size.width
            let h = proxy.size.height
            let diameter = min(Design.avatar, w * 0.1)
            ZStack(alignment: .topLeading) {
                Canvas { context, size in
                    let field = CGRect(origin: .zero, size: size)
                        .insetBy(dx: Design.md, dy: Design.md)
                    var lines = Path(roundedRect: field, cornerRadius: Design.sm)
                    lines.move(to: CGPoint(x: w / 2, y: field.minY))
                    lines.addLine(to: CGPoint(x: w / 2, y: field.maxY))
                    lines.addEllipse(in: CGRect(x: w / 2 - h * 0.16, y: h * 0.34,
                                                width: h * 0.32, height: h * 0.32))
                    for x in [field.minX, field.maxX - w * 0.12] {
                        lines.addRect(CGRect(x: x, y: h * 0.3, width: w * 0.12, height: h * 0.4))
                    }
                    context.stroke(lines, with: .color(colors.blue.opacity(0.28)), lineWidth: 1.5)
                }
                ForEach(teams.indices, id: \.self) { side in
                    ForEach(teams[side].ids.indices, id: \.self) { i in
                        let point = positions[i]
                        Text(String(teams[side].ids[i].prefix(1)))
                            .font(Design.caption)
                            .foregroundStyle(colors.onPrimary)
                            .frame(width: diameter, height: diameter)
                            .background(side == 0 ? colors.primary : colors.redKit, in: Circle())
                            .overlay(Circle().strokeBorder(colors.card, lineWidth: 2))
                            .position(x: w * (side == 0 ? point.x : 1 - point.x), y: h * point.y)
                    }
                }
            }
        }
        .dynamicTypeSize(...DynamicTypeSize.large)
        .background(colors.blueTint, in: RoundedRectangle(cornerRadius: Design.cardRadius))
    }
}
