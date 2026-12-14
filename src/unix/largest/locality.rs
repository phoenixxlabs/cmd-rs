use crate::win::{GetCurrentProcess, GetProcessAffinityMask, HANDLE};

// SYSTEM_LOGICAL_PROCESSOR_INFORMATION on Win64. Reserved also aligns the
// union. For RelationCache its first eight bytes contain level through size.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Record {
    mask: usize,
    relation: u32,
    reserved: u32,
    data: [u64; 2],
}
#[link(name = "kernel32")]
extern "system" {
    fn GetLogicalProcessorInformation(records: *mut Record, bytes: *mut u32) -> i32;
    fn GetCurrentThread() -> HANDLE;
    fn SetThreadAffinityMask(thread: HANDLE, mask: usize) -> usize;
}

fn select(records: &[Record], allowed: usize) -> usize {
    let (mut largest, mut runner_up, mut mask) = (0, 0, 0);
    for r in records {
        if r.relation != 2 || r.data[0] as u8 != 3 || !matches!(r.data[1] as u32, 0 | 2) {
            continue;
        }
        let size = r.data[0] >> 32;
        if size > largest {
            runner_up = largest;
            largest = size;
            mask = r.mask;
        } else {
            runner_up = runner_up.max(size);
        }
    }
    if runner_up > 0 && largest >= 2 * runner_up && mask.count_ones() >= 16 && mask & allowed == mask {
        mask
    } else {
        0
    }
}

// Directory opens share substantial filesystem state. On asymmetric L3
// systems keep a large pool together on the larger cache during traversal.
pub(super) fn preferred(jobs: usize) -> usize {
    if jobs < 16 {
        return 0;
    }
    let (mut allowed, mut system) = (0, 0);
    let mut records = [Record::default(); 256];
    let mut bytes = std::mem::size_of_val(&records) as u32;
    unsafe {
        if GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut system) == 0
            || allowed != system
            || system == usize::MAX
            || GetLogicalProcessorInformation(records.as_mut_ptr(), &mut bytes) == 0
        {
            return 0;
        }
    }
    select(&records[..bytes as usize / size_of::<Record>()], allowed)
}

pub(super) struct Placement(usize);
impl Placement {
    pub(super) fn enter(mask: usize) -> Self {
        Self(if mask == 0 { 0 } else { unsafe { SetThreadAffinityMask(GetCurrentThread(), mask) } })
    }
}
impl Drop for Placement {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                SetThreadAffinityMask(GetCurrentThread(), self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefer_only_a_distinct_available_large_cache() {
        let cache = |mask, mib: u64| Record { mask, relation: 2, data: [(mib << 52) | 3, 0], reserved: 0 };
        let big = cache(0xffff, 96);
        let small = cache(0xffff0000, 32);
        assert_eq!(select(&[small, big], 0xffffffff), 0xffff);
        assert_eq!(select(&[big, small], 0xffff0000), 0);
        assert_eq!(select(&[big], 0xffffffff), 0);
        assert_eq!(select(&[big, cache(0xffff0000, 96)], 0xffffffff), 0);
    }
}
