//! One length-prefixed UTF-16 path per pin, newest first. No filesystem probes.
use super::*;
use std::collections::HashSet;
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

pub(super) fn write(path: &Path, edits: Vec<(PathBuf, bool)>) -> io::Result<()> {
    let _lock = write_lock(path)?;
    // Merge only touched paths so another process can add independent pins.
    let old = read(path)?;
    let mut seen = HashSet::new();
    let pins = edits
        .into_iter()
        .rev()
        .chain(old.into_iter().map(|path| (path, true)));
    replace(path, |output| {
        output.write_all(MAGIC)?;
        for (folder, pinned) in pins {
            if !seen.insert(folder.clone()) || !pinned {
                continue;
            }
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
