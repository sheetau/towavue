//! One length-prefixed UTF-16 path per pin, in display order. No filesystem probes.
use super::*;
use std::io::BufRead;
use std::os::windows::ffi::{OsStrExt, OsStringExt};

const MAGIC: &[u8; 8] = b"TVPINS01";

pub(super) fn read(path: &Path) -> io::Result<Vec<PathBuf>> {
    let mut input = match File::open(path) {
        Ok(file) => io::BufReader::new(file),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut header = [0; 8];
    input.read_exact(&mut header)?;
    if &header != MAGIC {
        return Err(invalid());
    }
    let mut pins = Vec::new();
    while !input.fill_buf()?.is_empty() {
        let mut size = [0; 2];
        input.read_exact(&mut size)?;
        let count = usize::from(u16::from_le_bytes(size));
        if !(1..=32767).contains(&count) {
            return Err(invalid());
        }
        let mut bytes = vec![0; count * 2];
        input.read_exact(&mut bytes)?;
        let wide: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        if wide.contains(&0) {
            return Err(invalid());
        }
        pins.push(PathBuf::from(std::ffi::OsString::from_wide(&wide)));
    }
    Ok(pins)
}

pub(super) enum Edit {
    Set(PathBuf, bool),
    Move(PathBuf, PathBuf),
}

impl Edit {
    pub(super) fn apply(&self, pins: &mut Vec<PathBuf>) -> bool {
        match self {
            Self::Set(folder, true) if !folder.as_os_str().is_empty() && !pins.contains(folder) => {
                pins.push(folder.clone());
                true
            }
            Self::Set(folder, false) => {
                let old = pins.len();
                pins.retain(|path| path != folder);
                pins.len() != old
            }
            Self::Set(_, true) => false,
            Self::Move(folder, target) => super::move_pinned_folder(pins, folder, target),
        }
    }
}

pub(super) fn write(path: &Path, edits: Vec<Edit>) -> io::Result<()> {
    let _lock = write_lock(path)?;
    // Replay by identity on the latest file. An old window must neither
    // resurrect removed pins nor drop independent additions from other hosts.
    let mut pins = read(path)?;
    for edit in edits {
        edit.apply(&mut pins);
    }
    replace(path, |output| {
        output.write_all(MAGIC)?;
        for folder in pins {
            let wide: Vec<_> = folder.as_os_str().encode_wide().collect();
            if !(1..=32767).contains(&wide.len()) || wide.contains(&0) {
                return Err(invalid());
            }
            output.write_all(&(wide.len() as u16).to_le_bytes())?;
            for unit in wide {
                output.write_all(&unit.to_le_bytes())?;
            }
        }
        Ok(())
    })
}
