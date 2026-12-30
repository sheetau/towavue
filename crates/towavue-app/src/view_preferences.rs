use super::*;
use towavue_core::ListingOrder;
use towavue_runtime_windows::{ViewPreference as Key, ViewPreferences};

/// Each tab captures both families once; only an accepted resize changes the seeds.
pub(super) struct TimelineHeights {
    pub defaults: Arc<std::sync::Mutex<[f32; 2]>>,
    pub tabs: BTreeMap<TabId, [f32; 2]>,
}
impl Default for TimelineHeights {
    fn default() -> Self {
        Self {
            defaults: Arc::new(std::sync::Mutex::new([96.0; 2])),
            tabs: BTreeMap::new(),
        }
    }
}
impl TimelineHeights {
    fn seed(&mut self, tab: TabId) -> &mut [f32; 2] {
        self.tabs
            .entry(tab)
            .or_insert_with(|| *self.defaults.lock().expect("timeline height defaults"))
    }
}

pub(super) fn open(
    proxy: Option<EventLoopProxy<window_host::Event>>,
) -> Option<Arc<ViewPreferences>> {
    // Tests inject an owned store; never access the owner's settings.
    if cfg!(test) {
        return None;
    }
    let path = PathBuf::from(std::env::var_os("APPDATA")?)
        .join("towavue")
        .join("viewing.conf");
    let report = move |error| {
        towavue_runtime_windows::diagnostic!("Could not restore or save settings: {error}");
        if let Some(proxy) = &proxy {
            let _ = proxy.send_event(window_host::Event::ViewPreferenceFailed(error));
        }
    };
    match ViewPreferences::open(path, report.clone()) {
        Ok(store) => Some(Arc::new(store)),
        Err(error) => {
            report(error);
            None
        }
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn seek_step_seconds(&self) -> u16 {
        self.view_preferences
            .as_ref()
            .map_or(self.seek_step, |store| store.value(Key::SeekStep))
    }

    pub(super) fn seek_multiplier(&self) -> u16 {
        self.view_preferences
            .as_ref()
            .map_or(self.seek_multiplier, |store| {
                store.value(Key::SeekMultiplier)
            })
    }

    pub(super) fn set_seek_step(&mut self, seconds: u16) {
        self.seek_step = seconds;
        self.remember_preference(Key::SeekStep, seconds);
        self.request_redraw();
    }

    pub(super) fn set_seek_multiplier(&mut self, multiplier: u16) {
        self.seek_multiplier = multiplier;
        self.remember_preference(Key::SeekMultiplier, multiplier);
        self.request_redraw();
    }

    pub(super) fn subtitle_defaults(&self) -> subtitles::Appearance {
        self.view_preferences
            .as_ref()
            .map_or(self.subtitle_defaults, |store| subtitles::Appearance {
                scale_percent: store.value(Key::SubtitleScale),
                // Zero means authored placement. Explicit distances include 0%.
                edge_percent: store.value(Key::SubtitleEdge).checked_sub(1),
            })
    }

    pub(super) fn set_subtitle_defaults(&mut self, appearance: subtitles::Appearance) {
        self.subtitle_defaults = appearance;
        self.remember_preference(Key::SubtitleScale, appearance.scale_percent);
        self.remember_preference(
            Key::SubtitleEdge,
            appearance.edge_percent.map_or(0, |edge| edge + 1),
        );
    }

    pub(super) fn shows_fullscreen_seek_bar(&self) -> bool {
        self.view_preferences
            .as_ref()
            .map_or(self.fullscreen_seek_bar, |store| {
                store.value(Key::FullscreenSeekBar) != 0
            })
    }

    pub(super) fn uses_everything_dialogs(&self) -> bool {
        self.view_preferences
            .as_ref()
            .map_or(self.everything_dialogs, |store| {
                store.value(Key::EverythingDialogs) != 0
            })
    }

    pub(super) fn restore_view_preferences(&mut self, store: Option<Arc<ViewPreferences>>) {
        let Some(store) = store else { return };
        self.view_resize_mode = match store.value(Key::Resize) {
            1 => view_resize::Mode::KeepArea,
            2 => view_resize::Mode::KeepScale,
            _ => view_resize::Mode::Fit,
        };
        *self
            .timeline_heights
            .defaults
            .lock()
            .expect("timeline height defaults") = [
            f32::from(store.value(Key::TimelineHeight)),
            f32::from(store.value(Key::AnimationTimelineHeight)),
        ];
        self.volume_step_percent = store.value(Key::VolumeStep) as u8;
        self.nearest_images = store.value(Key::Nearest) != 0;
        let high = store.value(Key::Minification) != 0;
        if self.high_quality_minification != high {
            self.high_quality_minification = high;
            if let Some(context) = &self.ui_context {
                crate::image_color::set_thumbnail_quality(context, high);
            }
        }
        self.folder_navigation_loop = store.value(Key::FolderLoop) != 0;
        self.group_dropped_images = store.value(Key::GroupDroppedImages) != 0;
        *self
            .audio_modes
            .defaults
            .lock()
            .expect("audio mode defaults") = audio_playback::Modes {
            repeat: match store.value(Key::AudioRepeat) {
                1 => towavue_core::RepeatMode::All,
                2 => towavue_core::RepeatMode::StopAfterTrack,
                _ => towavue_core::RepeatMode::Off,
            },
            shuffled: store.value(Key::AudioShuffle) != 0,
        };
        self.expanded_media = store.value(Key::ExpandedMedia) != 0;
        self.fullscreen_seek_bar = store.value(Key::FullscreenSeekBar) != 0;
        self.everything_dialogs = store.value(Key::EverythingDialogs) != 0;
        self.tab_icons = store.value(Key::TabIcons) != 0;
        self.transparency_background = store.value(Key::TransparencyBackground) != 0;
        *self.filmstrip.defaults.lock().expect("filmstrip defaults") = filmstrip::Settings {
            visible: store.value(Key::FilmstripVisible) != 0,
            extent: f32::from(store.value(Key::FilmstripExtent)),
            filtered: store.value(Key::FilmstripFiltered) != 0,
        };
        self.filmstrip.position = store.value(Key::FilmstripPosition);
        self.reuse_folder_tab = store.value(Key::ReuseFolderTab);
        let pages = store.value(Key::ReadingPages);
        self.reading_settings = ReadingSettings {
            page_count: usize::from(pages / 100),
            first_page_count: usize::from(pages % 100),
            axis: if store.value(Key::ReadingAxis) == 0 {
                ReadingAxis::Horizontal
            } else {
                ReadingAxis::Vertical
            },
            reversed: store.value(Key::ReadingReversed) != 0,
        };
        *self
            .video_export_quality
            .lock()
            .expect("video export quality") = match store.value(Key::VideoQuality) {
            1 => towavue_runtime_windows::VideoExportQuality::Balanced,
            2 => towavue_runtime_windows::VideoExportQuality::Smaller,
            _ => towavue_runtime_windows::VideoExportQuality::High,
        };
        self.prefer_hardware_encode = store.value(Key::HardwareEncode) != 0;
        self.sync_listing_orders(&store);
        self.set_gallery_folder(store.gallery_folder());
        self.view_preferences = Some(store);
    }

    pub(super) fn sync_listing_orders(&mut self, store: &ViewPreferences) {
        let media = ListingOrder::decode(store.value(Key::MediaOrder), false).unwrap_or_default();
        let folders = ListingOrder::decode(store.value(Key::FolderOrder), true).unwrap_or_default();
        self.apply_listing_orders(media, folders);
    }

    pub(super) fn set_listing_order(&mut self, folders: bool, order: ListingOrder) {
        if !ListingOrder::valid_for(order.key, folders) {
            return;
        }
        if folders {
            self.remember_preference(Key::FolderOrder, order.encode());
            self.apply_listing_orders(self.media_order, order);
        } else {
            self.remember_preference(Key::MediaOrder, order.encode());
            self.apply_listing_orders(order, self.directory_order);
        }
    }

    fn apply_listing_orders(&mut self, media: ListingOrder, folders: ListingOrder) {
        let media_changed = self.media_order != media;
        if !media_changed && self.directory_order == folders {
            return;
        }
        if self.directory_order != folders {
            self.thumbnail_header
                .set_order(folders, self.ui_context.as_ref());
            self.directory_order = folders;
        }
        self.media_order = media;
        if let Some(generation) = self.folder_order.set_orders(media, folders)
            && let Some((pending, _)) = &mut self.pending_folder
        {
            *pending = generation;
        }
        if media_changed {
            // Saved tabs refresh on activation. An explicit image selection
            // always keeps its drop order, independent of the folder settings.
            for saved in self.retained_images.values_mut() {
                if !saved
                    .folder_snapshot
                    .as_ref()
                    .is_some_and(FolderSnapshot::is_image_selection)
                {
                    saved.folder_snapshot = None;
                }
            }
            for saved in self.retained_playback.values_mut() {
                saved.folder_snapshot = None;
            }
            self.image_tab_preparation = Default::default();
            for queue in self.audio_queues.values_mut() {
                queue.set_media_order(media);
            }
            self.reorder_gallery_folder();
            if self.pending_folder.is_none() {
                if self.reference_active() {
                    self.refresh_reference_folder();
                } else {
                    self.refresh_folder_snapshot();
                }
            }
        }
        self.request_redraw();
    }

    pub(super) fn groups_dropped_images(&self) -> bool {
        self.view_preferences
            .as_ref()
            .map_or(self.group_dropped_images, |store| {
                store.value(Key::GroupDroppedImages) != 0
            })
    }

    pub(super) fn shows_transparency_background(&self) -> bool {
        self.view_preferences
            .as_ref()
            .map_or(self.transparency_background, |store| {
                store.value(Key::TransparencyBackground) != 0
            })
    }

    pub(super) fn filmstrip_position(&self) -> CommandId {
        let index = self
            .view_preferences
            .as_ref()
            .map_or(self.filmstrip.position, |store| {
                store.value(Key::FilmstripPosition)
            });
        filmstrip::POSITIONS[usize::from(index)]
    }

    pub(super) fn seed_tab_preferences(&mut self, id: TabId) {
        if self
            .tabs
            .tabs()
            .iter()
            .any(|tab| tab.id == id && tab.target.media_kind() == MediaKind::Audio)
        {
            self.audio_modes.seed(id);
        }
        self.seed_playback_volume(id);
        self.timeline_heights.seed(id);
        self.filmstrip.seed(id);
    }

    pub(super) fn timeline_height(&mut self, animation: bool) -> f32 {
        let index = usize::from(animation);
        if let Some(id) = self.tabs.active_id() {
            self.timeline_heights.seed(id)[index]
        } else {
            self.timeline_heights
                .defaults
                .lock()
                .expect("timeline height defaults")[index]
        }
    }

    pub(super) fn remember_timeline_height(&mut self, height: f32, animation: bool) {
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let index = usize::from(animation);
        let value = &mut self.timeline_heights.seed(id)[index];
        if *value == height {
            return;
        }
        *value = height;
        self.timeline_heights
            .defaults
            .lock()
            .expect("timeline height defaults")[index] = height;
        if let Some(store) = &self.view_preferences
            && let Err(error) = store.remember(
                if animation {
                    Key::AnimationTimelineHeight
                } else {
                    Key::TimelineHeight
                },
                height.round().clamp(64.0, 16384.0) as u16,
            )
        {
            self.set_status(
                towavue_core::localization::formatted::view_preference_failed(
                    self.language(),
                    &towavue_runtime_windows::io_error_message(&error, self.language()),
                ),
            );
        }
    }

    // Only accepted preference commands reach this hook. Activation, restored
    // tab snapshots, close, and transient per-document modes never write defaults.
    pub(super) fn remember_view_choice(&mut self, command: CommandId) {
        use CommandId::*;
        let (key, value) = match command {
            ResizeViewFit | ResizeViewKeepArea | ResizeViewKeepScale => (
                Key::Resize,
                match self.view_resize_mode {
                    view_resize::Mode::Fit => 0,
                    view_resize::Mode::KeepArea => 1,
                    view_resize::Mode::KeepScale => 2,
                },
            ),
            VolumeStepTwo | VolumeStepFive | VolumeStepTen | CycleVolumeStep => {
                (Key::VolumeStep, u16::from(self.volume_step_percent))
            }
            ToggleGroupDroppedImages => (
                Key::GroupDroppedImages,
                u16::from(self.group_dropped_images),
            ),
            CycleAudioRepeat | AudioRepeatOff | AudioRepeatAll | AudioRepeatOne
            | AudioStopAfterTrack => {
                let repeat = self.audio_mode().0;
                let value = match repeat {
                    towavue_core::RepeatMode::Off => 0,
                    towavue_core::RepeatMode::All => 1,
                    towavue_core::RepeatMode::StopAfterTrack => 2,
                    towavue_core::RepeatMode::One => return,
                };
                let Some(tab) = self
                    .tabs
                    .active_id()
                    .and_then(|id| self.audio_modes.tabs.get_mut(&id))
                else {
                    return;
                };
                tab.repeat = repeat;
                self.audio_modes
                    .defaults
                    .lock()
                    .expect("audio mode defaults")
                    .repeat = repeat;
                (Key::AudioRepeat, value)
            }
            ToggleAudioShuffle => {
                let shuffled = self.audio_mode().1;
                let Some(tab) = self
                    .tabs
                    .active_id()
                    .and_then(|id| self.audio_modes.tabs.get_mut(&id))
                else {
                    return;
                };
                tab.shuffled = shuffled;
                self.audio_modes
                    .defaults
                    .lock()
                    .expect("audio mode defaults")
                    .shuffled = shuffled;
                (Key::AudioShuffle, u16::from(shuffled))
            }
            ToggleEverythingDialogs => (Key::EverythingDialogs, u16::from(self.everything_dialogs)),
            ToggleExpandedMedia => (Key::ExpandedMedia, u16::from(self.expanded_media)),
            ToggleFullscreenSeekBar => {
                (Key::FullscreenSeekBar, u16::from(self.fullscreen_seek_bar))
            }
            ToggleTabIcons => (Key::TabIcons, u16::from(self.tab_icons)),
            ToggleTransparencyBackground => (
                Key::TransparencyBackground,
                u16::from(self.transparency_background),
            ),
            ToggleFilmstrip => (
                Key::FilmstripVisible,
                u16::from(self.strip_settings().visible),
            ),
            FilmstripBottom | FilmstripTop | FilmstripLeft | FilmstripRight => {
                (Key::FilmstripPosition, self.filmstrip.position)
            }
            ToggleReuseFolderTab
            | ReuseFolderTabOff
            | ReuseFolderTabAll
            | ReuseFolderTabSameKind => (Key::ReuseFolderTab, self.reuse_folder_tab),
            ToggleImageInterpolation => (Key::Nearest, u16::from(self.nearest_images)),
            ToggleImageMinification => {
                (Key::Minification, u16::from(self.high_quality_minification))
            }
            FolderNavigationStop | FolderNavigationLoop => {
                (Key::FolderLoop, u16::from(self.folder_navigation_loop))
            }
            IncreaseReadingPages
            | DecreaseReadingPages
            | IncreaseReadingFirstPage
            | DecreaseReadingFirstPage => (
                Key::ReadingPages,
                (self.reading_settings.page_count * 100 + self.reading_settings.first_page_count)
                    as u16,
            ),
            ToggleReadingAxis => (
                Key::ReadingAxis,
                u16::from(self.reading_settings.axis == ReadingAxis::Vertical),
            ),
            ReverseReadingOrder => (
                Key::ReadingReversed,
                u16::from(self.reading_settings.reversed),
            ),
            ExportQualityHigh | ExportQualityBalanced | ExportQualitySmaller => (
                Key::VideoQuality,
                match self.video_export_quality() {
                    towavue_runtime_windows::VideoExportQuality::High => 0,
                    towavue_runtime_windows::VideoExportQuality::Balanced => 1,
                    towavue_runtime_windows::VideoExportQuality::Smaller => 2,
                },
            ),
            ToggleHardwareEncode => (Key::HardwareEncode, u16::from(self.prefer_hardware_encode)),
            _ => return,
        };
        self.remember_preference(key, value);
    }

    pub(super) fn remember_preference(&mut self, key: Key, value: u16) {
        if let Some(store) = &self.view_preferences
            && let Err(error) = store.remember(key, value)
        {
            self.set_status(
                towavue_core::localization::formatted::view_preference_failed(
                    self.language(),
                    &towavue_runtime_windows::io_error_message(&error, self.language()),
                ),
            );
        }
    }
}

#[cfg(test)]
mod order_tests {
    use super::*;
    use towavue_core::{OrderKey, SortDirection};

    #[test]
    fn media_and_folder_orders_persist_and_sync_independently() {
        let Some(root) = crate::tests::isolated_test_root(
            "view_preferences::order_tests::media_and_folder_orders_persist_and_sync_independently",
        ) else {
            return;
        };
        let open = || {
            Arc::new(
                ViewPreferences::open(root.join("orders.conf"), |e| panic!("{e}"))
                    .expect("open test preferences"),
            )
        };
        let mut first = Application::new(None, |_| {}).expect("create first window");
        let mut other = Application::new(None, |_| {}).expect("create second window");
        let store = open();
        first.restore_view_preferences(Some(store.clone()));
        assert_eq!(first.media_order, ListingOrder::default());
        let media = ListingOrder {
            key: OrderKey::Created,
            direction: SortDirection::Descending,
        };
        let folders = ListingOrder {
            key: OrderKey::Name,
            direction: SortDirection::Ascending,
        };
        first.handle_ui_action(UiAction::SetListingOrder(false, media));
        assert_eq!(first.directory_order, ListingOrder::default());
        first.handle_ui_action(UiAction::SetListingOrder(true, folders));
        other.sync_listing_orders(&store);
        assert_eq!(other.folder_order.media_order(), media);
        assert_eq!(other.directory_order, folders);
        drop(first);
        drop(store);
        let restored = open();
        assert_eq!(restored.value(Key::MediaOrder), media.encode());
        assert_eq!(restored.value(Key::FolderOrder), folders.encode());
        assert!(
            ListingOrder::decode(
                ListingOrder {
                    key: OrderKey::Size,
                    ..media
                }
                .encode(),
                true
            )
            .is_none()
        );
        assert!(ListingOrder::decode(u16::MAX, false).is_none());
    }
}
