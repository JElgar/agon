//! Shared mobile design tokens. Native clients convert these once at startup.
uniffi::setup_scaffolding!();

/// Opaque sRGB channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Rgb {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

const fn rgb(hex: u32) -> Rgb {
    assert!(hex <= 0xFFFFFF);
    let [_, red, green, blue] = hex.to_be_bytes();
    Rgb { red, green, blue }
}

#[derive(uniffi::Record)]
pub struct ColorTokens {
    pub canvas: Rgb,
    pub card: Rgb,
    pub ink: Rgb,
    pub secondary: Rgb,
    pub rule: Rgb,
    pub primary: Rgb,
    pub on_primary: Rgb,
    pub blue: Rgb,
    pub blue_tint: Rgb,
    pub clay: Rgb,
    pub red_kit: Rgb,
    pub banner_border: Rgb,
    pub banner_text: Rgb,
    pub banner_accent: Rgb,
    pub success: Rgb,
    pub success_tint: Rgb,
}

// Primary and kit fills stay dark enough for white lettering in both modes.
const LIGHT: ColorTokens = ColorTokens {
    banner_border: rgb(0xD6DEF8),
    banner_text: rgb(0x4A5270),
    banner_accent: rgb(0xE07A4F),
    success: rgb(0x145832),
    success_tint: rgb(0xDEEAE2),
    canvas: rgb(0xF6F4EF),
    card: rgb(0xFFFFFF),
    ink: rgb(0x16171A),
    secondary: rgb(0x606274),
    rule: rgb(0xEBE6DC),
    primary: rgb(0x2952D9),
    on_primary: rgb(0xFFFFFF),
    blue: rgb(0x2952D9),
    blue_tint: rgb(0xEAEFFC),
    clay: rgb(0xD2461B),
    red_kit: rgb(0xB73D17),
};

const DARK: ColorTokens = ColorTokens {
    banner_border: rgb(0x38496C),
    banner_text: rgb(0xC0CCE9),
    banner_accent: rgb(0xE07A4F),
    success: rgb(0x90E6AE),
    success_tint: rgb(0x1B3B33),
    canvas: rgb(0x101729),
    card: rgb(0x1B253B),
    ink: rgb(0xF6F4EF),
    secondary: rgb(0xC9CCD4),
    rule: rgb(0x303D56),
    blue: rgb(0x8FA8FF),
    blue_tint: rgb(0x223563),
    clay: rgb(0xFF9972),
    ..LIGHT
};

/// Logical points on iOS and density-independent pixels on Android.
#[derive(uniffi::Record)]
pub struct SizeTokens {
    pub xs: u16,
    pub sm: u16,
    pub md: u16,
    pub lg: u16,
    pub xl: u16,
    pub card_radius: u16,
    pub button_radius: u16,
    pub page_inset: u16,
    pub feed_avatar: u16,
    pub profile_avatar: u16,
    pub icon_badge: u16,
    pub date_badge: u16,
    pub border: u16,
    pub avatar: u16,
    pub content_width: u16,
    pub upcoming_width: u16,
    pub brand_ring: u16,
    pub ring_stroke: u16,
    pub team_dot: u16,
}

#[derive(Clone, Copy, uniffi::Enum)]
pub enum FontFace {
    Fraunces,
    DmSans,
    DmSansRegular,
    DmSansSemibold,
    DmSansBold,
    BricolageGrotesque,
    BricolageGrotesqueExtrabold,
}

#[derive(uniffi::Record)]
pub struct TextToken {
    pub face: FontFace,
    pub size: u16,
    pub line_height: u16,
}

#[derive(uniffi::Record)]
pub struct TypeTokens {
    pub brand: TextToken,
    pub title: TextToken,
    pub heading: TextToken,
    pub profile_name: TextToken,
    pub metric: TextToken,
    pub tile_title: TextToken,
    pub match_title: TextToken,
    pub greeting: TextToken,
    pub body: TextToken,
    pub detail: TextToken,
    pub caption: TextToken,
    pub badge: TextToken,
}

#[derive(uniffi::Record)]
pub struct DesignTokens {
    pub light: ColorTokens,
    pub dark: ColorTokens,
    pub sizes: SizeTokens,
    pub typography: TypeTokens,
}

/// Both appearances in one call. System appearance and text scaling remain native.
#[uniffi::export]
pub fn design_tokens() -> DesignTokens {
    use FontFace::*;
    let style = |face, size, line_height| TextToken {
        face,
        size,
        line_height,
    };
    DesignTokens {
        light: LIGHT,
        dark: DARK,
        sizes: SizeTokens {
            xs: 4,
            sm: 8,
            md: 12,
            lg: 16,
            xl: 24,
            card_radius: 20,
            button_radius: 16,
            page_inset: 32,
            feed_avatar: 36,
            profile_avatar: 84,
            icon_badge: 40,
            date_badge: 56,
            border: 1,
            avatar: 32,
            content_width: 580,
            upcoming_width: 300,
            brand_ring: 16,
            ring_stroke: 3,
            team_dot: 12,
        },
        typography: TypeTokens {
            brand: style(Fraunces, 24, 24),
            title: style(BricolageGrotesqueExtrabold, 20, 28),
            heading: style(BricolageGrotesque, 18, 28),
            profile_name: style(BricolageGrotesqueExtrabold, 24, 32),
            metric: style(BricolageGrotesqueExtrabold, 30, 30),
            tile_title: style(BricolageGrotesque, 16, 24),
            match_title: style(DmSansBold, 16, 24),
            greeting: style(DmSansSemibold, 16, 24),
            body: style(DmSans, 16, 24),
            detail: style(DmSansRegular, 14, 20),
            caption: style(DmSansRegular, 12, 16),
            badge: style(DmSansBold, 12, 16),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Rgb) -> f64 {
        fn linear(channel: u8) -> f64 {
            let c = f64::from(channel) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(color.red) + 0.7152 * linear(color.green) + 0.0722 * linear(color.blue)
    }

    #[test]
    fn text_meets_wcag_aa_in_both_appearances() {
        let tokens = design_tokens();
        for p in [tokens.light, tokens.dark] {
            for (text, background) in [
                (p.ink, p.canvas),
                (p.ink, p.card),
                (p.ink, p.blue_tint),
                (p.banner_text, p.blue_tint),
                (p.success, p.success_tint),
                (p.blue, p.blue_tint),
                (p.secondary, p.canvas),
                (p.secondary, p.card),
                (p.blue, p.card),
                (p.on_primary, p.primary),
                (p.on_primary, p.red_kit),
            ] {
                let a = luminance(text);
                let b = luminance(background);
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(
                    contrast >= 4.5,
                    "{text:?} on {background:?} has contrast {contrast}"
                );
            }
        }
    }

    #[test]
    fn type_and_spacing_scales_are_ordered() {
        let tokens = design_tokens();
        let type_scale = tokens.typography;
        assert!(type_scale.caption.size < type_scale.body.size);
        assert!(type_scale.body.size < type_scale.heading.size);
        assert!(type_scale.heading.size < type_scale.title.size);
        assert!(type_scale.title.size < type_scale.profile_name.size);
        assert!(type_scale.profile_name.size < type_scale.metric.size);
        assert!(type_scale.tile_title.size < type_scale.heading.size);
        let s = tokens.sizes;
        assert!(0 < s.xs && s.xs < s.sm && s.sm < s.md && s.md < s.lg && s.lg < s.xl);
    }
}
