//! Read access to the game's address space.

/// Read-only view of the target address space.
///
/// Implementations must return `false` for any unreadable range and must never
/// panic or fault: the reflection walker feeds it addresses taken from game
/// memory, which may be stale or garbage.
pub trait Memory {
    /// Copy `out.len()` bytes starting at `addr` into `out`.
    fn read(&self, addr: u64, out: &mut [u8]) -> bool;
}

/// Typed little-endian reads on top of [`Memory`].
pub trait MemoryExt: Memory {
    fn read_u8(&self, addr: u64) -> Option<u8> {
        let mut b = [0u8; 1];
        self.read(addr, &mut b).then_some(b[0])
    }
    fn read_u16(&self, addr: u64) -> Option<u16> {
        let mut b = [0u8; 2];
        self.read(addr, &mut b).then(|| u16::from_le_bytes(b))
    }
    fn read_u32(&self, addr: u64) -> Option<u32> {
        let mut b = [0u8; 4];
        self.read(addr, &mut b).then(|| u32::from_le_bytes(b))
    }
    fn read_i32(&self, addr: u64) -> Option<i32> {
        self.read_u32(addr).map(|v| v as i32)
    }
    fn read_u64(&self, addr: u64) -> Option<u64> {
        let mut b = [0u8; 8];
        self.read(addr, &mut b).then(|| u64::from_le_bytes(b))
    }
    fn read_f32(&self, addr: u64) -> Option<f32> {
        self.read_u32(addr).map(f32::from_bits)
    }
    /// FString: TCHAR* data, i32 length counting the NUL, i32 capacity. `None` when empty or unreadable.
    fn read_fstring(&self, addr: u64) -> Option<String> {
        let data = self.read_u64(addr).filter(|&d| d != 0)?;
        let len = usize::try_from(self.read_i32(addr + 8)?).ok().filter(|n| (2..=1024).contains(n))?;
        let mut bytes = vec![0u8; (len - 1) * 2];
        let units: Vec<u16> = self.read(data, &mut bytes).then(|| bytes.as_chunks::<2>().0.iter().map(|&b| u16::from_le_bytes(b)).collect())?;
        Some(String::from_utf16_lossy(&units))
    }
}

impl<M: Memory + ?Sized> MemoryExt for M {}

/// Slots of a `TMap<FString, UObject*>` at `map`, as (key, value). The sparse
/// array's free slots are not told apart here: callers keep only the entries whose
/// value checks out against its key.
pub fn string_object_map<M: Memory + ?Sized>(mem: &M, map: u64) -> Vec<(String, u64)> {
    // Set element: FString key (16), object pointer (8), HashNextId and HashIndex (4 + 4).
    const STRIDE: u64 = 32;
    let (Some(data), Some(num)) = (mem.read_u64(map), mem.read_i32(map + 8)) else { return Vec::new() };
    (0..num.clamp(0, 1 << 16) as u64)
        .filter_map(|i| {
            let at = data.checked_add(i * STRIDE)?;
            Some((mem.read_fstring(at)?, mem.read_u64(at + 16)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Buf(u64, Vec<u8>);
    impl Memory for Buf {
        fn read(&self, addr: u64, out: &mut [u8]) -> bool {
            let Some(at) = addr.checked_sub(self.0).and_then(|a| usize::try_from(a).ok()) else { return false };
            let Some(src) = self.1.get(at..at + out.len()) else { return false };
            out.copy_from_slice(src);
            true
        }
    }

    #[test]
    fn reads_string_keys_and_skips_free_slots() {
        let base = 0x1000u64;
        let mut m = vec![0u8; 0x200];
        let put = |m: &mut Vec<u8>, at: u64, b: &[u8]| m[(at - base) as usize..][..b.len()].copy_from_slice(b);
        // map header at base: elements at base+0x40, 2 slots
        put(&mut m, base, &(base + 0x40).to_le_bytes());
        put(&mut m, base + 8, &2i32.to_le_bytes());
        // slot 0: key "AB" (UTF-16 at base+0x100, len 3 with NUL), value 0xdead
        put(&mut m, base + 0x100, &[b'A', 0, b'B', 0, 0, 0]);
        put(&mut m, base + 0x40, &(base + 0x100).to_le_bytes());
        put(&mut m, base + 0x48, &3i32.to_le_bytes());
        put(&mut m, base + 0x50, &0xdeadu64.to_le_bytes());
        // slot 1: free (free-list ints where the string pointer would be)
        put(&mut m, base + 0x60, &[1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(string_object_map(&Buf(base, m), base), vec![("AB".to_string(), 0xdead)]);
    }
}
