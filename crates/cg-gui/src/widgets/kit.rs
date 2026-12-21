//! The page frame, cards, rows and dots, after the Mac's `PageKit.swift`.

use iced::widget::{center, column, container, opaque, row, scrollable, space, stack, text};
use iced::{Alignment, Background, Border, Color, Element, Font, Length, Theme, font};

pub use cg_ipc::describe::ui::Tone;

/// A tone as iced draws it: the Mac's system colours, so dots and badges read the same on
/// both platforms.
pub trait ToneColor {
    fn color(self) -> Color;
}

impl ToneColor for Tone {
    fn color(self) -> Color {
        match self {
            Tone::Green => Color::from_rgb8(0x34, 0xC7, 0x59),
            Tone::Orange => Color::from_rgb8(0xFF, 0x95, 0x00),
            Tone::Red => Color::from_rgb8(0xFF, 0x3B, 0x30),
            Tone::Blue => Color::from_rgb8(0x00, 0x7A, 0xFF),
            Tone::Purple => Color::from_rgb8(0xAF, 0x52, 0xDE),
            Tone::Gray => Color::from_rgb8(0x8E, 0x8E, 0x93),
        }
    }
}

/// The interface font: Noto Sans CJK SC (Source Han Sans, SIL OFL 1.1) draws Chinese and
/// Latin text alike, in every weight the app uses (Regular and Bold ship by default with
/// Ubuntu's and Fedora's desktops; the packages recommend it). Named rather than left to
/// iced's default, Fira Sans, which has no Chinese and no bold: each run of text then fell
/// back to a different system font (a serif for bold Chinese, another sans for bold Latin).
/// Every font in the app is this family with a weight, never iced's default font.
pub const FONT: Font = Font::with_name("Noto Sans CJK SC");

pub const SEMIBOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..FONT
};

pub const MEDIUM: Font = Font {
    weight: font::Weight::Medium,
    ..FONT
};

/// The colour of secondary text in this theme.
pub fn secondary_color(theme: &Theme) -> Color {
    theme.palette().text.scale_alpha(0.6)
}

/// Small text in the secondary colour.
pub fn secondary<'a>(content: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(content).size(12).style(|theme: &Theme| text::Style {
        color: Some(secondary_color(theme)),
    })
}

/// A page: its title, then the content centred at most 620 wide, scrolling, padded 24 / 20.
pub fn page<'a, M: 'a>(title: String, content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    page_width(title, content, 620.0)
}

/// [`page`], at most `max_width` wide.
pub fn page_width<'a, M: 'a>(
    title: String,
    content: impl Into<Element<'a, M>>,
    max_width: f32,
) -> Element<'a, M> {
    let body = column![text(title).size(20).font(SEMIBOLD), content.into()]
        .spacing(18)
        .width(Length::Fill);
    scrollable(
        container(container(body).max_width(max_width))
            .center_x(Length::Fill)
            .padding([20, 24]),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// A card: optional title, 10 px corners, 14 px padding, hairline edge.
pub fn card<'a, M: 'a>(
    title: Option<String>,
    content: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    let mut body = column![].spacing(10).width(Length::Fill);
    if let Some(title) = title {
        body = body.push(text(title).size(13).font(SEMIBOLD));
    }
    container(body.push(content.into()))
        .padding(14)
        .width(Length::Fill)
        .style(|theme: &Theme| {
            let palette = theme.extended_palette();
            container::Style {
                background: Some(Background::Color(
                    palette.background.weak.color.scale_alpha(0.35),
                )),
                border: Border {
                    color: palette.background.base.text.scale_alpha(0.1),
                    width: 1.0,
                    radius: 10.0.into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// A label (and optional explanation) on the left, a control on the right.
pub fn card_row<'a, M: 'a>(
    title: String,
    subtitle: Option<String>,
    trailing: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    let mut label = column![text(title).size(13)].spacing(2);
    if let Some(subtitle) = subtitle {
        label = label.push(secondary(subtitle).size(11));
    }
    row![label.width(Length::Fill), trailing.into()]
        .spacing(12)
        .align_y(Alignment::Center)
        .into()
}

/// A dialog over the page: the page dimmed and blocked, the box (at most `max_width` wide) in
/// the middle.
pub fn overlay<'a, M: 'a>(
    page: impl Into<Element<'a, M>>,
    content: impl Into<Element<'a, M>>,
    max_width: f32,
) -> Element<'a, M> {
    let dialog = container(content)
        .padding(20)
        .max_width(max_width)
        .style(|theme: &Theme| {
            let palette = theme.extended_palette();
            container::Style {
                background: Some(Background::Color(palette.background.base.color)),
                border: Border {
                    color: palette.background.base.text.scale_alpha(0.15),
                    width: 1.0,
                    radius: 10.0.into(),
                },
                ..container::Style::default()
            }
        });
    let backdrop = center(dialog).style(|_: &Theme| container::Style {
        background: Some(Background::Color(Color::BLACK.scale_alpha(0.3))),
        ..container::Style::default()
    });
    stack![page.into(), opaque(backdrop)].into()
}

/// Text to copy (an address, a command) in a grey field.
pub fn field<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(content)
        .padding([5, 8])
        .width(Length::Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(Background::Color(theme.palette().text.scale_alpha(0.06))),
            border: Border {
                radius: 6.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// A filled circle.
pub fn dot<'a, M: 'a>(tone: Tone, size: f32) -> Element<'a, M> {
    container(space())
        .width(size)
        .height(size)
        .style(move |_: &Theme| container::Style {
            background: Some(Background::Color(tone.color())),
            border: Border {
                radius: (size / 2.0).into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_font_is_the_interface_family() {
        assert_eq!(FONT.family, font::Family::Name("Noto Sans CJK SC"));
        assert_eq!(SEMIBOLD.family, FONT.family);
        assert_eq!(MEDIUM.family, FONT.family);
        // A font built from iced's default font falls back to whatever the system calls sans-serif.
        fn scan(dir: &std::path::Path) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    scan(&path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let source = std::fs::read_to_string(&path).unwrap();
                    let needle = ["Font::", "DEFAULT"].concat();
                    assert!(
                        !source.contains(&needle),
                        "{} uses {needle}",
                        path.display()
                    );
                }
            }
        }
        scan(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
        // The packages recommend the font: Debian/Ubuntu by package, Fedora by capability.
        let manifest = include_str!("../../../cg-service/Cargo.toml");
        assert!(manifest.contains("fonts-noto-cjk"));
        assert!(manifest.contains("\"font(notosanscjksc)\" = \"*\""));
    }
}
