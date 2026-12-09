use super::*;
use crate::subtitles::{Action, Settings};
use towavue_core::SubtitleDelay;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Field {
    Size,
    Position,
    Delay,
}

impl Field {
    pub(super) fn for_command(command: CommandId) -> Option<Self> {
        match command {
            CommandId::SubtitleTextSize => Some(Self::Size),
            CommandId::SubtitlePosition => Some(Self::Position),
            CommandId::SubtitleTiming => Some(Self::Delay),
            _ => None,
        }
    }

    pub(super) fn initial(self, settings: &Settings) -> i32 {
        match self {
            Self::Size => settings.appearance.scale_percent.into(),
            Self::Position => settings.appearance.edge_percent.unwrap_or(5).into(),
            Self::Delay => settings.delay.tenths(),
        }
    }

    fn bounds(self) -> std::ops::RangeInclusive<i32> {
        match self {
            Self::Size => 50..=300,
            Self::Position => 0..=50,
            Self::Delay => i32::MIN..=i32::MAX,
        }
    }

    pub(super) fn format(self, value: i32) -> String {
        if self == Self::Delay {
            format!("{:.1}", f64::from(value) / 10.0)
        } else {
            value.to_string()
        }
    }

    pub(super) fn parse(self, text: &str) -> Option<i32> {
        let text = text.trim();
        let value = if self == Self::Delay {
            let tenths = (text.replace(',', ".").parse::<f64>().ok()? * 10.0).round();
            if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&tenths) {
                return None;
            }
            tenths as i32
        } else {
            text.parse().ok()?
        };
        self.bounds().contains(&value).then_some(value)
    }

    pub(super) fn adjust(self, text: &mut String, navigation: Navigation) {
        if navigation.moved()
            && let Some(value) = self.parse(text)
        {
            let steps = navigation
                .steps
                .saturating_add(navigation.pages.saturating_mul(10));
            let bounds = self.bounds();
            let value = (i64::from(value).saturating_sub(steps as i64))
                .clamp(i64::from(*bounds.start()), i64::from(*bounds.end()));
            *text = self.format(value as i32);
        }
    }

    pub(crate) fn action(self, value: i32, settings: &Settings) -> Action {
        let mut appearance = settings.appearance;
        match self {
            Self::Size => appearance.scale_percent = value as u16,
            Self::Position => appearance.edge_percent = Some(value as u16),
            Self::Delay => return Action::Delay(SubtitleDelay::from_tenths(value)),
        }
        Action::Appearance(appearance)
    }

    pub(super) fn hint(self) -> Text {
        match self {
            Self::Size => Text::PaletteSubtitleSizeHint,
            Self::Position => Text::PaletteSubtitlePositionHint,
            Self::Delay => Text::PaletteSubtitleDelayHint,
        }
    }

    pub(super) fn unit(self) -> &'static str {
        if self == Self::Delay { "s" } else { "%" }
    }
}
