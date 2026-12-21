//! `SGD5`: the engine's shader file. Each record holds one shader container,
//! deflate-packed. The header tables are not decoded yet, so records are

pub const MAGIC: &[u8; 4] = b"SGD5";
const MARKER: [u8; 4] = 0x000D_DCE7_u32.to_le_bytes();
/// Containers are at most a few MiB; refuse to allocate for absurd sizes.
const MAX_UNPACKED: usize = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record<'a> {
    /// Offset of the marker in the file.
    pub offset: usize,
    /// Like `PS_<name>_<hash>_Wrapped`; `None` if the bytes before the
    /// record do not read as one.
    pub name: Option<&'a str>,
    /// Record type, meaning unknown (0x32 most shaders, 0x41 mesh shaders
    /// and some material families, 0x3c compute, 0x40, 0x42).
    pub kind: u8,
    packed: &'a [u8],
    unpacked_size: usize,
}

impl Record<'_> {
    /// The container, or `None` if the stream is corrupt.
    pub fn unpack(&self) -> Option<Vec<u8>> {
        self.unpack_with(&mut zlib_rs::Inflate::new(false, 15))
    }

    fn unpack_with(&self, state: &mut zlib_rs::Inflate) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let (mut in_pos, mut out_pos) = (0usize, 0usize);
        loop {
            if out_pos == self.unpacked_size {
                let mut extra = [0u8; 1];
                let status = state
                    .decompress(
                        &self.packed[in_pos..],
                        &mut extra,
                        zlib_rs::InflateFlush::NoFlush,
                    )
                    .ok()?;
                return (status == zlib_rs::Status::StreamEnd
                    && state.total_out() as usize == self.unpacked_size)
                    .then_some(out);
            }
            if out_pos == out.len() {
                let next_len = grown(out.len(), self.packed.len(), self.unpacked_size);
                // Queues charge capacity: never double past the declared size.
                out.reserve_exact(next_len - out_pos);
                out.resize(next_len, 0);
            }
            let status = state
                .decompress(
                    &self.packed[in_pos..],
                    &mut out[out_pos..],
                    zlib_rs::InflateFlush::NoFlush,
                )
                .ok()?;
            let next_in = state.total_in() as usize;
            let next_out = state.total_out() as usize;
            match status {
                zlib_rs::Status::StreamEnd => {
                    out.truncate(next_out);
                    return (next_out == self.unpacked_size).then_some(out);
                }
                zlib_rs::Status::Ok if next_in != in_pos || next_out != out_pos => {
                    in_pos = next_in;
                    out_pos = next_out;
                }
                zlib_rs::Status::Ok | zlib_rs::Status::BufError => return None,
            }
        }
    }
}

/// The output's next length: 4x the packed bytes first, then doubling; never past `declared`.
fn grown(len: usize, packed: usize, declared: usize) -> usize {
    if len == 0 {
        declared.min(packed.saturating_mul(4).max(4096))
    } else {
        len.saturating_mul(2).min(declared)
    }
}

/// An SGD5 file, or a file holding one (an archive: records are found by
/// their marker, so no index is needed).
pub fn is_sgd5(file: &[u8]) -> bool {
    memchr::memmem::find(file, MAGIC).is_some()
}

/// Every record in an SGD5 file, in file order.
pub fn records(file: &[u8]) -> impl Iterator<Item = Record<'_>> {
    memchr::memmem::find_iter(file, &MARKER).filter_map(|at| record(file, at))
}

// --- Streaming helpers ---
/// The complete records of a scan window, decoded in order; corrupt ones are skipped.
/// The decoder's allocation is reused, never its previous dictionary.
pub fn unpacked(file: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    let mut decoder = None;
    records(file).filter_map(move |record| {
        let state = decoder.get_or_insert_with(|| zlib_rs::Inflate::new(false, 15));
        let bytes = record.unpack_with(state);
        state.reset(false);
        bytes
    })
}

/// Record marker offsets and declared lengths from each marker; a body may end past the window.
pub fn record_headers(file: &[u8]) -> impl Iterator<Item = (usize, usize)> + '_ {
    memchr::memmem::find_iter(file, &MARKER).filter_map(|at| Some((at, header(file, at)?.0)))
}

fn header(file: &[u8], at: usize) -> Option<(usize, usize)> {
    let u32_at = |o: usize| {
        file.get(o..o + 4)
            .map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")) as usize)
    };
    let n = u32_at(at.checked_sub(4)?)?;
    let unpacked_size = u32_at(at + 8)?;
    if at < 6 || u32_at(at + 4)? != n || n < 12 || unpacked_size > MAX_UNPACKED {
        return None;
    }
    Some((n, unpacked_size))
}

fn record(file: &[u8], at: usize) -> Option<Record<'_>> {
    let (n, unpacked_size) = header(file, at)?;
    let nul = at - 6;
    Some(Record {
        offset: at,
        name: (file[nul] == 0).then(|| name_before(file, nul)).flatten(),
        kind: file[at - 5],
        packed: file.get(at + 12..at + n)?,
        unpacked_size,
    })
}

/// The printable name that ends at `nul` and follows its length byte.
fn name_before(file: &[u8], nul: usize) -> Option<&str> {
    let run = file[..nul]
        .iter()
        .rposition(|b| !b.is_ascii_graphic())
        .map_or(0, |p| p + 1);
    // From 32 characters on, the length byte is printable too.
    (run.saturating_sub(1)..nul)
        .find(|&l| usize::from(file[l]) == nul - l)
        .and_then(|l| std::str::from_utf8(&file[l + 1..nul]).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `data` as raw deflate stored blocks.
    fn stored(data: &[u8]) -> Vec<u8> {
        let chunks: Vec<&[u8]> = data.chunks(0xFFFF).collect();
        let mut out = Vec::new();
        for (i, chunk) in chunks.iter().enumerate() {
            let len = chunk.len() as u16;
            out.push(u8::from(i + 1 == chunks.len()));
            out.extend(len.to_le_bytes());
            out.extend((!len).to_le_bytes());
            out.extend(*chunk);
        }
        out
    }

    /// Records laid out as `header` reads them: NUL, kind, n, marker, n, declared size, body.
    fn file_with(records: &[(&[u8], usize)]) -> Vec<u8> {
        let mut file = Vec::new();
        for (packed, declared) in records {
            let n = (12 + packed.len()) as u32;
            file.extend([0, 0x32]);
            file.extend(n.to_le_bytes());
            file.extend(MARKER);
            file.extend(n.to_le_bytes());
            file.extend((*declared as u32).to_le_bytes());
            file.extend(*packed);
        }
        file
    }

    fn body(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn a_record_decodes_into_exactly_its_declared_size() {
        let data = body(70_000);
        let file = file_with(&[(&stored(&data), data.len())]);
        let out = records(&file)
            .next()
            .expect("one record")
            .unpack()
            .expect("decodes");
        assert_eq!(out, data);
        assert_eq!(out.capacity(), data.len());
    }

    #[test]
    fn a_corrupt_declared_size_cannot_make_a_huge_buffer() {
        assert_eq!(grown(0, 100, MAX_UNPACKED), 4096);
        let mut len = 0;
        for _ in 0..40 {
            len = grown(len, 100, 5000);
            assert!(len <= 5000);
        }
        assert_eq!(len, 5000);
        let small = stored(&body(100));
        let lying = file_with(&[(&small, MAX_UNPACKED)]);
        assert_eq!(records(&lying).next().expect("a record").unpack(), None);
        let absurd = file_with(&[(&small, MAX_UNPACKED + 1)]);
        assert_eq!(records(&absurd).count(), 0);
        assert_eq!(record_headers(&absurd).count(), 0);
    }

    #[test]
    fn unpacked_decodes_every_record_with_a_reset_decoder() {
        let (a, b) = (body(5000), body(300));
        let file = file_with(&[(&stored(&a), a.len()), (&stored(&b), b.len())]);
        assert_eq!(unpacked(&file).collect::<Vec<_>>(), vec![a, b]);
        assert_eq!(record_headers(&file).count(), 2);
    }
}
