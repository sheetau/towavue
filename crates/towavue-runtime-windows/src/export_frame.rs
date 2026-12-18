use super::*;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use towavue_core::MediaTime;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FILE_BASIC_INFO, FILE_ID_INFO, FILE_SHARE_READ, FileBasicInfo, FileIdInfo,
    GetFileInformationByHandleEx,
};

/// Identity of the current picture. Only the playback runtime can construct it;
/// copying it does not retain GPU pixels, a decoder, or a file lock.
#[derive(Clone, Debug)]
pub struct VideoFrameSnapshot {
    pub(crate) source: Arc<FrameSource>,
    pub(crate) time: MediaTime,
    pub(crate) track: Option<towavue_core::VideoTrackId>,
}

impl VideoFrameSnapshot {
    pub fn source_path(&self) -> &Path {
        &self.source.path
    }
    pub fn source_time(&self) -> MediaTime {
        self.time
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct FrameSource {
    path: PathBuf,
    stamp: Stamp,
}

impl FrameSource {
    /// Revalidate a source without retaining a file lock between decode runs.
    pub(crate) fn matches_current(&self) -> bool {
        SourceLease::open(&self.path)
            .is_ok_and(|lease| lease.source.as_ref() == self && lease.verify_path().is_ok())
    }
}

#[derive(Debug, Eq, PartialEq)]
struct Stamp {
    volume: u64,
    id: [u8; 16],
    length: u64,
    created: i64,
    written: i64,
    changed: i64,
}

impl Stamp {
    fn read(file: &File) -> io::Result<Self> {
        let mut identity = FILE_ID_INFO::default();
        let mut basic = FILE_BASIC_INFO::default();
        // SAFETY: the borrowed File owns this handle throughout both synchronous
        // queries; each pointer addresses its matching, initialized native type.
        unsafe {
            let handle = HANDLE(file.as_raw_handle());
            GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                (&raw mut identity).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
            .map_err(io::Error::other)?;
            GetFileInformationByHandleEx(
                handle,
                FileBasicInfo,
                (&raw mut basic).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
            .map_err(io::Error::other)?;
        }
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::other(crate::RecoveryDetail::from(
                towavue_core::localization::Text::FrameSourceRegularFile,
            )));
        }
        Ok(Self {
            volume: identity.VolumeSerialNumber,
            id: identity.FileId.Identifier,
            length: metadata.len(),
            created: basic.CreationTime,
            written: basic.LastWriteTime,
            changed: basic.ChangeTime,
        })
    }

    fn same_file(&self, other: &Self) -> bool {
        self.volume == other.volume && self.id == other.id
    }
}

/// A short-lived read lease used during decoder opening or a frame export, never
/// for the whole playback session. Windows rejects competing data writes/deletes.
pub(crate) struct SourceLease {
    file: File,
    pub(crate) source: Arc<FrameSource>,
}

impl SourceLease {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let path = std::path::absolute(path)?;
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)?;
        let stamp = Stamp::read(&file)?;
        Ok(Self {
            file,
            source: Arc::new(FrameSource { path, stamp }),
        })
    }

    pub(crate) fn verify_path(&self) -> io::Result<()> {
        let current = File::open(&self.source.path)?;
        if Stamp::read(&current)? != self.source.stamp
            || Stamp::read(&self.file)? != self.source.stamp
        {
            return Err(io::Error::other(crate::RecoveryDetail::from(
                towavue_core::localization::Text::ExportFrameSourceChanged,
            )));
        }
        Ok(())
    }
}

pub fn export_video_frame(
    frame: &VideoFrameSnapshot,
    target: &Path,
    operations: &[EditOperation],
) -> Result<ExportOutcome, ExportError> {
    export_cancellable(frame, target, operations, &AtomicBool::new(false))
}

pub(super) fn export_cancellable(
    frame: &VideoFrameSnapshot,
    target: &Path,
    operations: &[EditOperation],
    cancelled: &AtomicBool,
) -> Result<ExportOutcome, ExportError> {
    publish_frame(
        frame.source_path(),
        Some(&frame.source.stamp),
        target,
        cancelled,
        || {
            crate::decode::frame_png::edited_video_track_frame_png(
                frame.source_path(),
                frame.track,
                frame.time,
                operations,
                &|| cancelled.load(Ordering::Relaxed),
            )
            .map_err(|error| {
                if matches!(error, crate::DecodeError::ConsumerClosed) {
                    ExportError::Cancelled
                } else {
                    crate::ExportFailure::decode(None, error).into()
                }
            })
        },
    )
}

pub(super) fn export_icon(
    image: &crate::DecodedImage,
    index: usize,
    source: &Path,
    target: &Path,
    cancelled: &AtomicBool,
) -> Result<ExportOutcome, ExportError> {
    let frame = image
        .frames
        .get(index)
        .filter(|f| {
            image.is_icon()
                && (1..=256).contains(&f.width)
                && (1..=256).contains(&f.height)
                && f.rgba.len() == (f.width * f.height * 4) as usize
        })
        .ok_or(ExportError::Message(Text::ImageRequestedFrameMissing))?;
    publish_frame(source, None, target, cancelled, || {
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, frame.width, frame.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let failure = |e| ExportError::Output(io::Error::other(e));
        let mut writer = encoder.write_header().map_err(failure)?;
        writer.write_image_data(&frame.rgba).map_err(failure)?;
        writer.finish().map_err(failure)?;
        Ok(png)
    })
}

fn publish_frame(
    source: &Path,
    expected: Option<&Stamp>,
    target: &Path,
    cancelled: &AtomicBool,
    encode: impl FnOnce() -> Result<Vec<u8>, ExportError>,
) -> Result<ExportOutcome, ExportError> {
    check_cancelled(cancelled)?;
    if same_path(source, target) {
        return Err(ExportError::SameAsSource);
    }
    if target
        .extension()
        .is_none_or(|extension| !extension.eq_ignore_ascii_case("png"))
    {
        return Err(ExportError::Message(Text::ExportFramePngRequired));
    }
    let lease = SourceLease::open(source).map_err(ExportError::Output)?;
    if expected.is_some_and(|stamp| lease.source.stamp != *stamp) {
        return Err(ExportError::Message(Text::ExportFrameSourceChanged));
    }
    match File::open(target) {
        Ok(file)
            if Stamp::read(&file)
                .map_err(ExportError::Output)?
                .same_file(&lease.source.stamp) =>
        {
            return Err(ExportError::SameAsSource);
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(ExportError::Output(error)),
    }
    let staging = StagedExport::new(target)?;
    let png = encode()?;
    check_cancelled(cancelled)?;
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&staging.output)
        .map_err(ExportError::Output)?;
    for chunk in png.chunks(64 * 1024) {
        check_cancelled(cancelled)?;
        output.write_all(chunk).map_err(ExportError::Output)?;
    }
    drop(output);
    lease.verify_path().map_err(ExportError::Output)?;
    staging.publish(target, cancelled, None)?;
    drop(lease);
    Ok(ExportOutcome {
        used_hardware_encoder: false,
    })
}

#[cfg(test)]
#[path = "export_frame/tests.rs"]
mod tests;
