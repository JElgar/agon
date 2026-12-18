import SwiftUI

private extension Rgb {
    var color: Color {
        Color(.sRGB, red: Double(red) / 255, green: Double(green) / 255, blue: Double(blue) / 255)
    }
}

private extension TextToken {
    var font: Font {
        let name = switch face {
        case .fraunces: "Fraunces-SemiBoldItalic"
        case .dmSans: "DMSans-Medium"
        case .dmSansRegular: "DMSans-Regular"
        case .dmSansSemibold: "DMSans-SemiBold"
        case .dmSansBold: "DMSans-Bold"
        case .bricolageGrotesque: "BricolageGrotesque-Bold"
        case .bricolageGrotesqueExtrabold: "BricolageGrotesque-ExtraBold"
        }
        return .custom(name, size: CGFloat(size))
    }
}

struct Palette {
    let canvas, card, ink, secondary, rule: Color
    let bannerBorder, bannerText, bannerAccent, success, successTint: Color
    let primary, onPrimary, blue, blueTint, clay, redKit: Color

    init(_ tokens: ColorTokens) {
        bannerBorder = tokens.bannerBorder.color
        bannerText = tokens.bannerText.color
        bannerAccent = tokens.bannerAccent.color
        success = tokens.success.color
        successTint = tokens.successTint.color
        canvas = tokens.canvas.color
        card = tokens.card.color
        ink = tokens.ink.color
        secondary = tokens.secondary.color
        rule = tokens.rule.color
        primary = tokens.primary.color
        onPrimary = tokens.onPrimary.color
        blue = tokens.blue.color
        blueTint = tokens.blueTint.color
        clay = tokens.clay.color
        redKit = tokens.redKit.color
    }
}

enum Design {
    // Static initialization keeps appearance changes and view updates local.
    private static let tokens = designTokens()
    static let light = Palette(tokens.light)
    static let dark = Palette(tokens.dark)

    static let xs = CGFloat(tokens.sizes.xs)
    static let sm = CGFloat(tokens.sizes.sm)
    static let md = CGFloat(tokens.sizes.md)
    static let lg = CGFloat(tokens.sizes.lg)
    static let xl = CGFloat(tokens.sizes.xl)
    static let cardRadius = CGFloat(tokens.sizes.cardRadius)
    static let buttonRadius = CGFloat(tokens.sizes.buttonRadius)
    static let pageInset = CGFloat(tokens.sizes.pageInset)
    static let feedAvatar = CGFloat(tokens.sizes.feedAvatar)
    static let profileAvatar = CGFloat(tokens.sizes.profileAvatar)
    static let iconBadge = CGFloat(tokens.sizes.iconBadge)
    static let dateBadge = CGFloat(tokens.sizes.dateBadge)
    static let border = CGFloat(tokens.sizes.border)
    static let avatar = CGFloat(tokens.sizes.avatar)
    static let contentWidth = CGFloat(tokens.sizes.contentWidth)
    static let upcomingWidth = CGFloat(tokens.sizes.upcomingWidth)
    static let brandRing = CGFloat(tokens.sizes.brandRing)
    static let ringStroke = CGFloat(tokens.sizes.ringStroke)
    static let teamDot = CGFloat(tokens.sizes.teamDot)

    static let brand = tokens.typography.brand.font
    static let title = tokens.typography.title.font
    static let heading = tokens.typography.heading.font
    static let profileName = tokens.typography.profileName.font
    static let metric = tokens.typography.metric.font
    static let tileTitle = tokens.typography.tileTitle.font
    static let matchTitle = tokens.typography.matchTitle.font
    static let greeting = tokens.typography.greeting.font
    static let body = tokens.typography.body.font
    static let detail = tokens.typography.detail.font
    static let caption = tokens.typography.caption.font
    static let badge = tokens.typography.badge.font
}
