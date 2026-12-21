//! Versioned, bounded edit journal for an update restart. Persist input steps
//! (including redo), never pointers, cached pixels, or computed timelines.
use super::*;
use crate::{AudioTrackId, AudioTrackTarget, TimeRange, TimelineEdit, VideoResize, VideoRotation};

fn filter(value: ResampleFilter) -> i64 {
    match value {
        ResampleFilter::Nearest => 0,
        ResampleFilter::Bilinear => 1,
        ResampleFilter::Bicubic => 2,
        ResampleFilter::Lanczos => 3,
    }
}

fn encode(op: EditOperation, out: &mut Vec<i64>) {
    use EditOperation::*;
    let float = |v: f32| i64::from(v.to_bits());
    let size = |(x, y): (u32, u32)| [i64::from(x), i64::from(y)];
    match op {
        RotateClockwise => out.push(1),
        RotateCounterclockwise => out.push(2),
        FlipHorizontal => out.push(3),
        FlipVertical => out.push(4),
        SetTrimStart(t) => out.extend([5, t.as_nanoseconds()]),
        SetTrimEnd(t) => out.extend([6, t.as_nanoseconds()]),
        SetVolume(v) => out.extend([7, float(v)]),
        SetRate(v) => out.extend([8, float(v)]),
        Crop(c) => out.extend([9, c.x.into(), c.y.into(), c.width.into(), c.height.into()]),
        RotateImage(v) => {
            out.extend([10, v.tenths().into()]);
            out.extend(size(v.source_size()));
        }
        RotateVideo(v) => {
            out.extend([11, v.tenths().into()]);
            out.extend(size(v.source_size()));
            out.push(float(v.source_pixel_aspect()));
        }
        Resize(v) => {
            out.push(12);
            out.extend(size(v.size()));
            out.push(filter(v.filter));
        }
        ResizeVideo(v) => {
            out.push(13);
            out.extend(size(v.size()));
            out.push(filter(v.filter()));
            out.extend(size(v.source_size()));
            out.push(float(v.source_pixel_aspect()));
        }
        AdjustColor(v) => {
            out.extend([14, v.saturation().into(), v.points().len() as i64]);
            for &(x, y) in v.points() {
                out.extend([i64::from(x), i64::from(y)]);
            }
        }
        SetAudioTrackOutput(target, on) => out.extend([
            15,
            match target {
                AudioTrackTarget::All => -1,
                AudioTrackTarget::Track(id) => id.index() as i64,
            },
            on.into(),
        ]),
        Timeline(edit) => {
            let (code, range, arg) = match edit {
                TimelineEdit::Keep(r) => (16, r, 0),
                TimelineEdit::Delete(r) => (17, r, 0),
                TimelineEdit::SetVolume(r, v) => (18, r, float(v)),
                TimelineEdit::ScaleVolume(r, v) => (19, r, float(v)),
                TimelineEdit::Stretch(r, t) => (20, r, t.as_nanoseconds()),
            };
            out.extend([
                code,
                range.start().as_nanoseconds(),
                range.end().as_nanoseconds(),
                arg,
            ]);
        }
    }
}

struct Reader<'a>(&'a [i64]);
impl Reader<'_> {
    fn read<T: TryFrom<i64>>(&mut self) -> Option<T> {
        let (n, rest) = self.0.split_first()?;
        self.0 = rest;
        (*n).try_into().ok()
    }
    fn flag(&mut self) -> Option<bool> {
        match self.read::<u8>()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
    fn time(&mut self) -> Option<MediaTime> {
        Some(MediaTime::from_nanoseconds(
            self.read::<u64>()?.try_into().ok()?,
        ))
    }
    fn size(&mut self) -> Option<(u32, u32)> {
        Some((self.read()?, self.read()?))
    }
    fn filter(&mut self) -> Option<ResampleFilter> {
        [
            ResampleFilter::Nearest,
            ResampleFilter::Bilinear,
            ResampleFilter::Bicubic,
            ResampleFilter::Lanczos,
        ]
        .get(self.read::<usize>()?)
        .copied()
    }
    fn float(&mut self) -> Option<f32> {
        let v = f32::from_bits(self.read()?);
        v.is_finite().then_some(v)
    }
    fn op(&mut self) -> Option<EditOperation> {
        use EditOperation::*;
        Some(match self.read::<u8>()? {
            1 => RotateClockwise,
            2 => RotateCounterclockwise,
            3 => FlipHorizontal,
            4 => FlipVertical,
            5 => SetTrimStart(self.time()?),
            6 => SetTrimEnd(self.time()?),
            7 => SetVolume(self.float()?),
            8 => SetRate(self.float()?),
            9 => {
                let c = PixelCrop {
                    x: self.read()?,
                    y: self.read()?,
                    width: self.read()?,
                    height: self.read()?,
                };
                c.x.checked_add(c.width)?;
                c.y.checked_add(c.height)?;
                if c.width == 0 || c.height == 0 {
                    return None;
                }
                Crop(c)
            }
            10 => RotateImage(ImageRotation::new(self.read()?, self.size()?)?),
            11 => RotateVideo(VideoRotation::new(
                self.read()?,
                self.size()?,
                self.float()?,
            )?),
            12 => {
                let (w, h) = self.size()?;
                Resize(ImageResize::new(w, h, self.filter()?)?)
            }
            13 => ResizeVideo(VideoResize::new(
                self.size()?,
                self.filter()?,
                self.size()?,
                self.float()?,
            )?),
            14 => {
                let sat = self.read()?;
                let mut points = Vec::new();
                for _ in 0..self.read::<u8>()? {
                    points.push((self.read()?, self.read()?));
                }
                AdjustColor(ImageColor::new(&points, sat)?)
            }
            15 => {
                let track = match self.read::<i64>()? {
                    -1 => AudioTrackTarget::All,
                    i => AudioTrackTarget::Track(AudioTrackId::from_index(i.try_into().ok()?)),
                };
                SetAudioTrackOutput(track, self.flag()?)
            }
            tag @ 16..=20 => {
                let range = TimeRange::new(self.time()?, self.time()?)?;
                Timeline(match tag {
                    18 => TimelineEdit::SetVolume(range, self.float()?),
                    19 => TimelineEdit::ScaleVolume(range, self.float()?),
                    20 => TimelineEdit::Stretch(range, self.time()?),
                    _ => {
                        if self.read::<i64>()? != 0 {
                            return None;
                        }
                        if tag == 16 {
                            TimelineEdit::Keep(range)
                        } else {
                            TimelineEdit::Delete(range)
                        }
                    }
                })
            }
            _ => return None,
        })
    }
    fn ops(&mut self, kind: MediaKind) -> Option<Vec<EditOperation>> {
        let count = self.read::<usize>()?;
        if count > 100_000 || count > self.0.len() {
            return None;
        }
        (0..count)
            .map(|_| self.op().filter(|op| op.applies_to(kind)))
            .collect()
    }
}

impl EditHistory {
    pub fn restart_journal(&self) -> Vec<i64> {
        let mut out = vec![
            1,
            self.cursor as i64,
            self.saved_cursor.map_or(-1, |x| x as i64),
            self.saved_source_matches.into(),
            self.source_available.into(),
            self.source_duration.map_or(-1, |t| t.as_nanoseconds()),
            self.image_matches_saved.into(),
        ];
        for list in [&self.steps, &self.saved_operations] {
            out.push(list.len() as i64);
            for op in list {
                encode(*op, &mut out);
            }
        }
        out
    }

    pub fn from_restart_journal(words: &[i64], kind: MediaKind) -> Option<Self> {
        let mut input = Reader(words);
        if input.read::<u8>()? != 1 {
            return None;
        }
        let cursor = input.read()?;
        let saved_cursor = match input.read::<i64>()? {
            -1 => None,
            n => Some(n.try_into().ok()?),
        };
        let saved_source_matches = input.flag()?;
        let source_available = input.flag()?;
        let source_duration = match input.read::<i64>()? {
            -1 => None,
            n if n > 0 => Some(MediaTime::from_nanoseconds(n)),
            _ => return None,
        };
        let image_matches_saved = input.flag()?;
        let steps = input.ops(kind)?;
        let saved_operations = input.ops(kind)?;
        if !input.0.is_empty()
            || cursor > steps.len()
            || saved_cursor.is_some_and(|n| n > steps.len())
        {
            return None;
        }
        let mut result = Self {
            cursor,
            saved_cursor,
            saved_source_matches,
            source_available,
            source_duration,
            steps,
            saved_operations,
            ..Default::default()
        };
        result.refresh_timeline_equivalence();
        result.image_matches_saved = image_matches_saved;
        Some(result)
    }
}

#[test]
fn journal_keeps_saved_branch_and_redo_and_rejects_truncated_operations() {
    let mut history = EditHistory::default();
    let kind = MediaKind::Image;
    history.push(EditOperation::RotateClockwise, kind);
    history.mark_saved();
    history.push(
        EditOperation::Resize(ImageResize::new(640, 480, ResampleFilter::Lanczos).expect("size")),
        kind,
    );
    history.push(EditOperation::FlipVertical, kind);
    assert!(history.undo());
    let words = history.restart_journal();
    for i in 0..words.len() {
        assert!(EditHistory::from_restart_journal(&words[..i], kind).is_none());
    }
    let mut restored = EditHistory::from_restart_journal(&words, kind).expect("journal");
    assert_eq!(restored, history);
    assert!(restored.redo() && restored.is_dirty());
    assert!(restored.undo() && restored.undo() && !restored.is_dirty());
}
