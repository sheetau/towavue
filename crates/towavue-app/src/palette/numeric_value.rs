use super::*;
use crate::subtitles::Action;
use towavue_core::SubtitleDelay;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Field {
    SeekStep,
    SeekMultiplier,
    Size,
    Position,
    Delay,
}

impl Field {
    pub(super) fn for_command(command: CommandId) -> Option<Self> {
        match command {
            CommandId::SeekStep => Some(Self::SeekStep),
            CommandId::SeekMultiplier => Some(Self::SeekMultiplier),
            CommandId::SubtitleTextSize => Some(Self::Size),
            CommandId::SubtitlePosition => Some(Self::Position),
            CommandId::SubtitleTiming => Some(Self::Delay),
            _ => None,
        }
    }

    pub(super) fn initial<N: Fn(crate::AppEvent) + Send + Sync + 'static>(
        self,
        app: &crate::Application<N>,
    ) -> i32 {
        match self {
            Self::SeekStep => app.seek_step_seconds().into(),
            Self::SeekMultiplier => app.seek_multiplier().into(),
            Self::Size => app.subtitle_settings().appearance.scale_percent.into(),
            Self::Position => app
                .subtitle_settings()
                .appearance
                .edge_percent
                .unwrap_or(5)
                .into(),
            Self::Delay => app.subtitle_settings().delay.tenths(),
        }
    }

    pub(crate) fn bounds(self) -> std::ops::RangeInclusive<i32> {
        match self {
            Self::SeekStep => 1..=60,
            Self::SeekMultiplier => 2..=20,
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

    pub(crate) fn apply<N: Fn(crate::AppEvent) + Send + Sync + 'static>(
        self,
        value: i32,
        app: &mut crate::Application<N>,
    ) {
        if !self.bounds().contains(&value) {
            return;
        }
        match self {
            Self::SeekStep => app.set_seek_step(value as u16),
            Self::SeekMultiplier => app.set_seek_multiplier(value as u16),
            Self::Delay => {
                app.apply_subtitle_action(Action::Delay(SubtitleDelay::from_tenths(value)))
            }
            Self::Size | Self::Position => {
                let mut appearance = app.subtitle_settings().appearance;
                if self == Self::Size {
                    appearance.scale_percent = value as u16;
                } else {
                    appearance.edge_percent = Some(value as u16);
                }
                app.apply_subtitle_action(Action::Appearance(appearance));
            }
        }
    }

    pub(crate) fn hint(self) -> Text {
        match self {
            Self::SeekStep => Text::PaletteSeekStepHint,
            Self::SeekMultiplier => Text::PaletteSeekMultiplierHint,
            Self::Size => Text::PaletteSubtitleSizeHint,
            Self::Position => Text::PaletteSubtitlePositionHint,
            Self::Delay => Text::PaletteSubtitleDelayHint,
        }
    }

    pub(crate) fn unit(self) -> &'static str {
        match self {
            Self::SeekStep | Self::Delay => "s",
            Self::SeekMultiplier => "×",
            Self::Size | Self::Position => "%",
        }
    }
}
