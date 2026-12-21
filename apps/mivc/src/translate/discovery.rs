//! Find shader containers in a file before reading their bodies: packed SGD5
//! records first, then raw DXBC, read in file order so a hard drive streams.

use std::borrow::Cow;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;

use memchr::memmem;
use mivc_game::sgd5;
use mivc_shader::Container;

use crate::shader::MAX_FILE;

// --- Windows and limits ---
const BLOCK: usize = 1 << 20;
// Matches mivc-shader's DXBC parser: an impossible part table is no candidate.
const MAX_DXBC_PARTS: usize = 256;
// A marker at a block's last byte still sees an SGD5 record's size or a DXBC header.
const BEFORE: usize = 6;
const AFTER: usize = 31;

fn reserve(buf: &mut Vec<u8>, size: usize) -> io::Result<()> {
    buf.try_reserve_exact(size)
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))
}

fn u32_at(data: &[u8], at: usize) -> Option<usize> {
    data.get(at..at + 4)
        .map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")) as usize)
}

// --- Candidate spans ---
/// Nearby candidates share one read; an overlapping pair is never split.
fn cover(spans: &mut Vec<Range<usize>>, bytes: Range<usize>) {
    if let Some(last) = spans.last_mut()
        && (bytes.start < last.end || bytes.end - last.start <= BLOCK)
    {
        last.end = last.end.max(bytes.end);
    } else {
        spans.push(bytes);
    }
}

/// Emits the containers of a slice; stops when `emit` declines one.
fn visit_slice(data: &[u8], packed: bool, emit: &mut impl FnMut(Cow<'_, [u8]>) -> bool) -> bool {
    if packed {
        return sgd5::unpacked(data).all(|bytes| emit(Cow::Owned(bytes)));
    }
    for at in memmem::find_iter(data, b"DXBC") {
        if let Ok(shader) = Container::parse(&data[at..])
            && !emit(Cow::Borrowed(&data[at..at + shader.size]))
        {
            return false;
        }
    }
    true
}

/// Every container in `path`, packed before raw. Stops early when `emit` returns false.
pub(super) fn visit(path: &Path, mut emit: impl FnMut(Cow<'_, [u8]>) -> bool) -> io::Result<()> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if len > MAX_FILE {
        return Ok(());
    }
    let len = len as usize;
    if len <= BLOCK {
        let mut data = Vec::new();
        reserve(&mut data, len)?;
        file.take(len as u64).read_to_end(&mut data)?;
        if sgd5::is_sgd5(&data) && !visit_slice(&data, true, &mut emit) {
            return Ok(());
        }
        visit_slice(&data, false, &mut emit);
        return Ok(());
    }
    scan(&mut file, len, emit)
}

// --- Windowed scan ---
fn scan(
    input: &mut (impl Read + Seek),
    mut len: usize,
    mut emit: impl FnMut(Cow<'_, [u8]>) -> bool,
) -> io::Result<()> {
    let (mut raw, mut packed, mut archive) = (Vec::new(), Vec::new(), false);
    let mut buf = Vec::new();
    reserve(&mut buf, len.min(BLOCK + BEFORE + AFTER))?;
    let (mut previous, mut start) = (0usize, 0usize);
    while start < len {
        let left = start.saturating_sub(BEFORE);
        let right = (start + BLOCK + AFTER).min(len);
        buf.drain(..left - previous);
        previous = left;
        // A file can shrink between metadata and the read: inspect only what arrived.
        let need = right - left - buf.len();
        if input.by_ref().take(need as u64).read_to_end(&mut buf)? < need {
            len = left + buf.len();
        }
        let until = (start + BLOCK).min(len);
        let data = &buf[..];
        archive = archive || sgd5::is_sgd5(data);
        let from = start - left;
        let markers = &data[from..(until - left + 3).min(data.len())];
        for pos in memmem::find_iter(markers, b"DXBC") {
            let at = start + pos;
            if len - at >= 32 {
                let word = from + pos + 24;
                let (Some(size), Some(parts)) = (u32_at(data, word), u32_at(data, word + 4)) else {
                    continue;
                };
                if (32..=len - at).contains(&size)
                    && parts <= MAX_DXBC_PARTS
                    && parts <= (size - 32) / 4
                {
                    cover(&mut raw, at..at + size);
                }
            }
        }
        for (offset, size) in sgd5::record_headers(data) {
            let at = left + offset;
            if (start..until).contains(&at) && size <= len - at {
                cover(&mut packed, at - BEFORE..at + size);
            }
        }
        start = until;
    }
    for (spans, is_packed) in [(&packed, true), (&raw, false)] {
        if is_packed && !archive {
            continue;
        }
        for range in spans {
            if range.start >= len {
                break;
            }
            input.seek(SeekFrom::Start(range.start as u64))?;
            let size = range.end.min(len) - range.start;
            buf.clear();
            reserve(&mut buf, size)?;
            if input.by_ref().take(size as u64).read_to_end(&mut buf)? < size {
                len = range.start + buf.len();
            }
            if !visit_slice(&buf, is_packed, &mut emit) {
                return Ok(());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn raw(id: u8, size: usize) -> Vec<u8> {
        let mut data = vec![0; size];
        data[..4].copy_from_slice(b"DXBC");
        data[4] = id;
        data[24..28].copy_from_slice(&(size as u32).to_le_bytes());
        data
    }

    fn whole(data: &[u8]) -> Vec<Vec<u8>> {
        crate::shader::sources(data)
            .into_iter()
            .filter_map(|s| s.bytes().map(Cow::into_owned))
            .collect()
    }

    fn windowed(data: &[u8]) -> Vec<Vec<u8>> {
        let mut got = Vec::new();
        scan(&mut Cursor::new(data), data.len(), |s| {
            got.push(s.into_owned());
            true
        })
        .unwrap();
        got
    }

    #[test]
    fn windowed_scan_matches_a_whole_file_read_across_block_edges() {
        for offset in [
            BLOCK - 31,
            BLOCK - 3,
            BLOCK - 1,
            BLOCK,
            BLOCK + 1,
            BLOCK + 5,
        ] {
            let mut data = vec![0; 3 * BLOCK + 2];
            data[..32].copy_from_slice(&raw(1, 32));
            data[offset..offset + 32].copy_from_slice(&raw(2, 32));
            assert_eq!(windowed(&data), whole(&data));
            assert_eq!(windowed(&data).len(), 2);
        }
    }

    #[test]
    fn nested_containers_are_emitted_once_per_offset() {
        let mut data = raw(1, 2 * BLOCK + 32);
        for at in [BLOCK - 1, BLOCK + 31, 2 * BLOCK] {
            data[at..at + 32].copy_from_slice(&raw(2, 32));
        }
        assert_eq!(windowed(&data).len(), 4);
        assert_eq!(windowed(&data), whole(&data));
    }

    #[test]
    fn a_declined_container_stops_the_scan() {
        let mut data = vec![0; 2 * BLOCK];
        data[..32].copy_from_slice(&raw(1, 32));
        data[BLOCK + 8..BLOCK + 40].copy_from_slice(&raw(2, 32));
        let mut n = 0;
        scan(&mut Cursor::new(&data), data.len(), |_| {
            n += 1;
            false
        })
        .unwrap();
        assert_eq!(n, 1);
    }
}
