//! Read only the $MFT extents of a local NTFS volume. The hot loop keeps
//! file references and sizes; only contenders need path resolution.
use super::{interrupted, Options, Relaxed, State};
use crate::win::*;
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null_mut;

const MASK: u64 = (1 << 48) - 1;
const CHUNK: usize = 1024 * 1024;
const BAD: &str = "inconsistent NTFS metadata";
type Result<T> = std::result::Result<T, String>;

fn field<const N: usize>(b: &[u8], i: usize) -> Option<[u8; N]> {
    b.get(i..)?.get(..N)?.try_into().ok()
}
fn word(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(field(b, i)?))
}
fn dword(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(field(b, i)?))
}
fn quad(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(field(b, i)?))
}

fn control(h: HANDLE, code: u32, input: &[u8], out: &mut [u8]) -> Result<usize> {
    let mut n = 0;
    let ptr = if input.is_empty() { std::ptr::null() } else { input.as_ptr().cast() };
    if unsafe { DeviceIoControl(h, code, ptr, input.len() as u32, out.as_mut_ptr().cast(), out.len() as u32, &mut n, null_mut()) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(n as usize)
}

#[derive(PartialEq, Eq)]
struct Geometry {
    serial: u64,
    cluster: u64,
    record: usize,
    length: u64,
    first: u64,
    capacity: u64,
}
impl Geometry {
    fn read(h: HANDLE) -> Result<Self> {
        let mut b = [0; 96];
        if control(h, 0x90064, &[], &mut b)? < 96 {
            return Err(BAD.into());
        } // FSCTL_GET_NTFS_VOLUME_DATA
        Self::parse(&b).ok_or_else(|| "unsupported NTFS geometry".into())
    }
    fn parse(b: &[u8]) -> Option<Self> {
        let sector = dword(b, 40)? as usize;
        let cluster = dword(b, 44)? as u64;
        let record = dword(b, 48)? as usize;
        let length = quad(b, 56)?;
        let first = quad(b, 64)?.checked_mul(cluster)?;
        let capacity = quad(b, 16)?.checked_mul(cluster)?;
        if !sector.is_power_of_two()
            || !(512..=4096).contains(&sector)
            || !cluster.is_power_of_two()
            || cluster < sector as u64
            || !record.is_power_of_two()
            || !(sector..=65536).contains(&record)
            || first == 0
            || first.checked_add(record as u64)? > capacity
            || length == 0
            || length > capacity
            || !length.is_multiple_of(record as u64)
        {
            return None;
        }
        Some(Self { serial: quad(b, 0)?, cluster, record, length, first, capacity })
    }
}

fn read_at(h: HANDLE, pos: u64, b: &mut [u8]) -> Result<()> {
    let mut read = 0;
    let offset = i64::try_from(pos).map_err(|_| BAD)?;
    // Each volume handle is private to this scan. No writes, locks or flushes.
    if unsafe { SetFilePointerEx(h, offset, null_mut(), 0) } == 0
        || unsafe { ReadFile(h, b.as_mut_ptr(), b.len() as u32, &mut read, null_mut()) } == 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    if read as usize != b.len() {
        return Err("short volume read".into());
    }
    Ok(())
}

// Verify the update sequence on every 512-byte stride before interpreting
// attributes. A torn record invalidates the scan, not just that one file.
fn fixup(b: &mut [u8]) -> Option<()> {
    if b.get(..4)? != b"FILE" {
        return None;
    }
    let start = word(b, 4)? as usize;
    let count = word(b, 6)? as usize;
    if start < 8 || count != b.len() / 512 + 1 || start + count * 2 > 510 {
        return None;
    }
    let tag = word(b, start)?;
    for i in 1..count {
        let end = i * 512;
        if word(b, end - 2)? != tag {
            return None;
        }
        b.copy_within(start + 2 * i..start + 2 * i + 2, end - 2);
    }
    Some(())
}

fn attrs(b: &[u8], mut visit: impl FnMut(u32, &[u8]) -> Option<()>) -> Option<()> {
    let end = dword(b, 24)? as usize;
    let mut rest = b.get(..end)?.get(word(b, 20)? as usize..)?;
    loop {
        let kind = dword(rest, 0)?;
        if kind == u32::MAX {
            return Some(());
        }
        let n = dword(rest, 4)? as usize;
        if n < 24 || !n.is_multiple_of(8) {
            return None;
        }
        visit(kind, rest.get(..n)?)?;
        rest = rest.get(n..)?;
    }
}
fn resident(a: &[u8]) -> Option<&[u8]> {
    if a[8] != 0 {
        return None;
    }
    a.get(word(a, 20)? as usize..)?.get(..dword(a, 16)? as usize)
}

#[derive(Clone, Copy)]
struct Extent {
    pos: u64,
    len: u64,
}

// Decode mapping pairs only for the unnamed stream of $MFT. Run lengths
// are unsigned and cluster offsets are signed deltas relative to the last run.
fn mapping(a: &[u8], g: &Geometry, runs: &mut BTreeMap<u64, Extent>) -> Option<()> {
    if a[8] != 1 || word(a, 12)? != 0 {
        return None;
    }
    let mut data = a.get(word(a, 32)? as usize..)?;
    let mut vcn = quad(a, 16)?;
    let mut lcn = 0i64;
    while *data.first()? != 0 {
        let (n, m) = ((data[0] & 15) as usize, (data[0] >> 4) as usize);
        if !(1..=8).contains(&n) || !(1..=8).contains(&m) {
            return None;
        }
        let mut len = [0u8; 8];
        len[..n].copy_from_slice(data.get(1..=n)?);
        let clusters = u64::from_le_bytes(len);
        let mut delta = [if *data.get(n + m)? & 128 != 0 { 255 } else { 0 }; 8];
        delta[..m].copy_from_slice(&data[n + 1..=n + m]);
        lcn = lcn.checked_add(i64::from_le_bytes(delta))?;
        let pos = u64::try_from(lcn).ok()?.checked_mul(g.cluster)?;
        let len = clusters.checked_mul(g.cluster)?;
        let start = vcn.checked_mul(g.cluster)?;
        if pos == 0
            || len == 0
            || pos.checked_add(len)? > g.capacity
            || start.checked_add(len)? > g.capacity
            || !len.is_multiple_of(g.record as u64)
            || runs.insert(start, Extent { pos, len }).is_some()
        {
            return None;
        }
        vcn = vcn.checked_add(clusters)?;
        data = &data[n + m + 1..];
    }
    (vcn == quad(a, 24)?.checked_add(1)?).then_some(())
}
fn mft_runs(b: &[u8], g: &Geometry, runs: &mut BTreeMap<u64, Extent>) -> Option<()> {
    attrs(b, |kind, a| {
        if kind == 0x80 && a[9] == 0 {
            mapping(a, g, runs)?
        }
        Some(())
    })
}

// Keep ties until we have the full paths for the final alphabetical ordering.
#[derive(Default)]
struct Candidates {
    sizes: BTreeMap<u64, Vec<u64>>,
    count: usize,
    discarded: bool,
    cutoff: u64,
}
impl Candidates {
    fn add(&mut self, size: u64, id: u64, limit: usize) -> Option<()> {
        if size < self.cutoff {
            self.discarded = true;
            return Some(());
        }
        self.sizes.entry(size).or_default().push(id);
        self.count += 1;
        while self.count >= limit {
            let (&smallest, group) = self.sizes.first_key_value()?;
            if self.count - group.len() < limit {
                self.cutoff = smallest;
                break;
            }
            self.discarded = true;
            self.count -= group.len();
            self.sizes.pop_first();
        }
        (self.count <= limit + 65536).then_some(())
    }
}

fn stream_size(a: &[u8], allocated: bool) -> Option<u64> {
    match a[8] {
        0 => {
            let n = resident(a)?.len() as u64;
            Some(if allocated { n.next_multiple_of(8) } else { n })
        }
        1 if !allocated => quad(a, 48),
        1 if word(a, 12)? & 0x8001 != 0 => quad(a, 64),
        1 => quad(a, 40),
        _ => None,
    }
}

fn inspect(b: &[u8], ordinal: u64, top: &mut Candidates, o: &Options) -> Option<(u64, u64)> {
    let flags = word(b, 22)?;
    let base = quad(b, 32)?;
    if flags & 2 != 0 {
        return Some((0, u64::from(base == 0)));
    }
    let id = if base != 0 { base } else { ordinal | ((word(b, 16)? as u64) << 48) };
    let mut size = None;
    let mut skip = false;
    attrs(b, |kind, a| {
        match kind {
            0x10 => skip = dword(resident(a)?, 32)? & FILE_ATTRIBUTE_REPARSE_POINT != 0,
            0x80 if a[9] == 0 && (a[8] == 0 || quad(a, 16)? == 0) => size = Some(stream_size(a, o.allocated)?),
            _ => (),
        }
        Some(())
    })?;
    if skip {
        return Some((0, 0));
    }
    if let Some(bytes) = size {
        top.add(bytes, id, o.limit + 32)?;
        return Some((1, 0));
    }
    Some((0, 0))
}

// Aligned storage for unbuffered volume reads.
struct Buffer(Vec<u8>);
impl Buffer {
    fn new() -> Self {
        Self(vec![0u8; CHUNK + 4096])
    }
    fn bytes(&mut self, n: usize) -> &mut [u8] {
        let pad = self.0.as_ptr().align_offset(4096);
        &mut self.0[pad..pad + n]
    }
}

fn read_run(
    h: HANDLE,
    run: Extent,
    parallel: bool,
    buffer: &mut Buffer,
    mut consume: impl FnMut(u64, &mut [u8]) -> Result<()>,
) -> Result<()> {
    use std::sync::mpsc::channel;
    if !parallel || run.len < 4 * CHUNK as u64 {
        let mut pos = 0;
        while pos < run.len && !interrupted() {
            let n = (run.len - pos).min(CHUNK as u64) as usize;
            let batch = buffer.bytes(n);
            read_at(h, run.pos + pos, batch)?;
            consume(pos, batch)?;
            pos += n as u64;
        }
        return Ok(());
    }
    // One private file pointer, two buffers. Parse the previous batch
    // while the next contiguous volume read is in progress.
    std::thread::scope(|scope| {
        let (spare, empty) = channel::<Buffer>();
        let (send, full) = channel();
        for _ in 0..2 {
            spare.send(Buffer::new()).map_err(|_| BAD)?;
        }
        let producer = std::thread::Builder::new()
            .spawn_scoped(scope, move || -> Result<()> {
                let mut pos = 0;
                while pos < run.len && !interrupted() {
                    let Ok(mut buf) = empty.recv() else { break };
                    let n = (run.len - pos).min(CHUNK as u64) as usize;
                    read_at(h, run.pos + pos, buf.bytes(n))?;
                    if send.send((pos, n, buf)).is_err() {
                        break;
                    }
                    pos += n as u64;
                }
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        // On error drop both endpoints before joining the blocked reader.
        let result = (move || -> Result<()> {
            for (pos, n, mut buf) in full {
                if interrupted() {
                    break;
                }
                consume(pos, buf.bytes(n))?;
                let _ = spare.send(buf);
            }
            Ok(())
        })();
        producer.join().map_err(|_| "volume reader stopped")??;
        result
    })
}

fn raw_scan(h: HANDLE, g: &Geometry, s: &State, o: &Options) -> Result<Candidates> {
    let mut storage = Buffer::new();
    let mut runs = BTreeMap::new();
    let first = storage.bytes(g.record);
    read_at(h, g.first, first)?;
    fixup(first).ok_or("invalid MFT header")?;
    mft_runs(first, g, &mut runs).ok_or("invalid MFT mapping")?;
    if runs.get(&0).map(|r| r.pos) != Some(g.first) {
        return Err(BAD.into());
    }
    let mut top = Candidates { cutoff: s.cutoff.load(Relaxed), ..Default::default() };
    let mut logical = 0;
    while logical < g.length && !interrupted() {
        let mut run = *runs.get(&logical).ok_or("incomplete MFT mapping")?;
        // Adjacent mappings can share a read even across attribute boundaries.
        while let Some(next) = runs.get(&(logical + run.len)) {
            if run.pos + run.len != next.pos {
                break;
            }
            run.len = run.len.checked_add(next.len).ok_or(BAD)?;
        }
        let len = run.len.min(g.length - logical);
        read_run(h, Extent { len, ..run }, o.jobs > 1, &mut storage, |at, batch| {
            let (mut files, mut dirs) = (0, 0);
            for (i, b) in batch.chunks_exact_mut(g.record).enumerate() {
                let ordinal = (logical + at) / g.record as u64 + i as u64;
                if ordinal == 0 || b[..4] == [0; 4] {
                    continue;
                }
                if &b[..4] != b"FILE" {
                    return Err("invalid file record".into());
                }
                if b[22] & 1 == 0 {
                    continue;
                }
                fixup(b).ok_or("file record changed during scan")?;
                let base = quad(b, 32).ok_or(BAD)?;
                if base != 0 && base & MASK == 0 {
                    mft_runs(b, g, &mut runs).ok_or("invalid MFT continuation")?;
                } else if ordinal >= 24 && (base == 0 || base & MASK >= 24) {
                    let (f, d) = inspect(b, ordinal, &mut top, o).ok_or("unsupported file record or excessive ties")?;
                    files += f;
                    dirs += d;
                }
            }
            s.files.fetch_add(files, Relaxed);
            s.dirs.fetch_add(dirs, Relaxed);
            Ok(())
        })?;
        logical += len;
    }
    Ok(top)
}

// Resolve only shortlisted records and their ancestors. Windows can return the
// preceding live record, so check the ordinal AND sequence number before use.
struct Resolver {
    volume: HANDLE,
    buf: Vec<u8>,
    folders: HashMap<u64, PathBuf>,
}
impl Resolver {
    fn names(&mut self, id: u64, directory: bool) -> Result<Vec<(u64, OsString)>> {
        let used = control(self.volume, 0x90068, &(id & MASK).to_le_bytes(), &mut self.buf)?;
        let bytes = self.buf.get(..used).ok_or(BAD)?;
        let n = dword(bytes, 8).ok_or(BAD)? as usize;
        let b = bytes.get(12..).and_then(|v| v.get(..n)).ok_or(BAD)?;
        if quad(bytes, 0).ok_or(BAD)? & MASK != id & MASK
            || word(b, 16).ok_or(BAD)? as u64 != id >> 48
            || (word(b, 22).ok_or(BAD)? & 3) != if directory { 3 } else { 1 }
        {
            return Err("file reference changed".into());
        }
        let mut names = Vec::new();
        let mut links = 0;
        attrs(b, |kind, a| {
            if kind == 0x10 && dword(resident(a)?, 32)? & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return None;
            }
            if kind == 0x30 {
                links += 1;
                let f = resident(a)?;
                if *f.get(65)? != 2 {
                    let len = *f.get(64)? as usize;
                    let text = f.get(66..)?.get(..len * 2)?;
                    let wide: Vec<_> = text.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect();
                    if wide.is_empty() || wide.iter().any(|x| matches!(x, 0 | 47 | 58 | 92)) || wide == [46] || wide == [46, 46] {
                        return None;
                    }
                    names.push((quad(f, 0)?, OsString::from_wide(&wide)));
                }
            }
            Some(())
        })
        .ok_or("invalid name or reparse point")?;
        if names.is_empty() || links < word(b, 18).ok_or(BAD)? {
            return Err("split filename attributes".into());
        }
        Ok(names)
    }
    fn parent(&mut self, id: u64, depth: usize) -> Result<Option<PathBuf>> {
        if id & MASK == 5 {
            return Ok(self.folders.get(&5).cloned());
        }
        if id & MASK == 11 {
            return Ok(None);
        } // NTFS $Extend subtree
        if depth >= 256 || id & MASK < 24 {
            return Err("unsupported directory ancestry".into());
        }
        if let Some(path) = self.folders.get(&id) {
            return Ok(Some(path.clone()));
        }
        let mut names = self.names(id, true)?;
        if names.len() != 1 {
            return Err(BAD.into());
        }
        let (parent, name) = names.pop().unwrap();
        let Some(dir) = self.parent(parent, depth + 1)? else { return Ok(None) };
        let path = dir.join(name);
        self.folders.insert(id, path.clone());
        Ok(Some(path))
    }
}

pub(super) fn scan(h: HANDLE, root: &std::path::Path, state: &State, o: &Options) -> Result<()> {
    let g = Geometry::read(h)?;
    let top = raw_scan(h, &g, state, o)?;
    let mut resolver = Resolver { volume: h, buf: vec![0; g.record + 16], folders: HashMap::from([(5, root.to_owned())]) };
    for (bytes, ids) in top.sizes.into_iter().rev() {
        if bytes < state.cutoff.load(Relaxed) {
            break;
        }
        for id in ids {
            if interrupted() {
                return Ok(());
            }
            let names = resolver.names(id, false)?;
            for (parent, name) in names {
                let Some(dir) = resolver.parent(parent, 0)? else { continue };
                let path = dir.join(name);
                let m = match std::fs::symlink_metadata(&path) {
                    Ok(m) => m,
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                        state.problem(&path, e);
                        continue;
                    }
                    Err(e) => return Err(e.to_string()),
                };
                use std::os::windows::fs::MetadataExt;
                let attr = m.file_attributes();
                if !m.is_file() || attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    return Err(BAD.into());
                }
                let actual = if o.allocated { super::walk::allocated(&path, attr).map_err(|e| e.to_string())? } else { m.len() };
                if bytes != actual {
                    return Err("file size changed during scan".into());
                }
                state.offer(o.limit, bytes, || path);
            }
        }
    }
    if top.discarded && state.cutoff.load(Relaxed) < top.cutoff {
        return Err("insufficient verified candidates".into());
    }
    if Geometry::read(h)? != g {
        return Err("MFT geometry changed during scan".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torn_record_is_rejected() {
        let mut b = [0; 1024];
        b[..8].copy_from_slice(b"FILE\x30\0\x03\0");
        b[48..54].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
        b[510..512].copy_from_slice(&[1, 2]);
        assert!(fixup(&mut b.clone()).is_none());
        b[1022..].copy_from_slice(&[1, 2]);
        fixup(&mut b).unwrap();
        assert_eq!(&b[510..512], &[3, 4]);
        assert_eq!(&b[1022..], &[5, 6]);
    }

    #[test]
    fn fragmented_mapping_checks_volume_bounds_and_signed_deltas() {
        let g = Geometry { serial: 1, cluster: 4096, record: 1024, length: 12288, first: 49152, capacity: 65536 };
        let mut a = [0; 80];
        a[8] = 1;
        a[24] = 2;
        a[32] = 64;
        a[64..71].copy_from_slice(&[0x11, 2, 12, 0x11, 1, 0xfd, 0]);
        let mut runs = BTreeMap::new();
        mapping(&a, &g, &mut runs).unwrap();
        assert_eq!(runs[&8192].pos, 9 * 4096);
        assert!(mapping(&a[..70], &g, &mut BTreeMap::new()).is_none());
        for bad in [1, 0x10, 0x99] {
            a[64] = bad;
            assert!(mapping(&a, &g, &mut BTreeMap::new()).is_none());
        }
        a[64] = 0x11;
        a[66] = 15;
        assert!(mapping(&a, &g, &mut BTreeMap::new()).is_none());
    }

    #[test]
    fn sparse_stream_needs_physical_size() {
        let mut a = [0; 72];
        a[8] = 1;
        a[13] = 128;
        a[48] = 100;
        a[64] = 8;
        assert_eq!(stream_size(&a, false), Some(100));
        assert_eq!(stream_size(&a, true), Some(8));
        assert_eq!(stream_size(&a[..64], true), None);
    }

    #[test]
    fn tied_candidates_survive_until_the_whole_group_is_out() {
        let mut c = Candidates::default();
        for (i, size) in [3, 3, 4, 1].into_iter().enumerate() {
            c.add(size, i as u64, 2).unwrap();
        }
        assert_eq!(c.sizes[&3], vec![0, 1]);
        c.add(4, 4, 2).unwrap();
        assert_eq!((c.count, c.cutoff), (2, 4));
    }
}
