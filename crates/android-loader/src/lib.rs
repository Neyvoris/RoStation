//! Loader for unmodified Android x86-64 shared objects.
//!
//! It maps, relocates and initialises a library and never patches its code. Anything it does
//! not support is reported as an error instead of being skipped.
#![cfg_attr(not(test), no_std)]
extern crate alloc;
use alloc::{string::{String, ToString}, vec::Vec};

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_TLS: u32 = 7;
const PAGE: usize = 0x4000; // PS4 page size; a multiple of the 4 KiB used on Linux

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotElf64,
    NotX86_64(u16),
    NotSharedObject(u16),
    Truncated(&'static str),
    NoDynamic,
    /// Two segments with different rights share one 16 KiB page.
    PageConflict { vaddr: u64 },
    TlsSegment,
    Unsupported { what: &'static str, value: u64 },
    Missing(Vec<String>),
    Memory { op: &'static str, code: i32 },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prot { R, RW, RX, RWX }

/// Memory of the platform the library is loaded on.
pub trait Memory {
    /// Reserve zeroed, readable and writable memory aligned to 16 KiB.
    fn map(&mut self, len: usize) -> Result<*mut u8, i32>;
    /// # Safety
    /// `ptr..ptr+len` must lie inside a region returned by `map`.
    unsafe fn protect(&mut self, ptr: *mut u8, len: usize, prot: Prot) -> Result<(), i32>;
}

#[derive(Debug, Clone, Copy)]
struct Segment { flags: u32, off: usize, vaddr: usize, filesz: usize, memsz: usize }

#[derive(Debug, Clone, Default)]
struct Dynamic {
    symtab: usize, strtab: usize, strsz: usize,
    rela: usize, relasz: usize, jmprel: usize, pltrelsz: usize,
    relr: usize, relrsz: usize,
    aps2: usize, aps2sz: usize,
    hash: usize, gnu_hash: usize,
    init: usize, init_array: usize, init_arraysz: usize,
    needed: Vec<usize>, soname: Option<usize>,
}

/// A parsed library that has not been mapped yet.
pub struct Image<'a> { data: &'a [u8], segs: Vec<Segment>, dynamic: Dynamic, tls: bool }

fn rd<const N: usize>(d: &[u8], o: usize) -> Option<[u8; N]> { d.get(o..o.checked_add(N)?)?.try_into().ok() }
fn r16(d: &[u8], o: usize) -> Result<u16, Error> { rd(d, o).map(u16::from_le_bytes).ok_or(Error::Truncated("u16")) }
fn r32(d: &[u8], o: usize) -> Result<u32, Error> { rd(d, o).map(u32::from_le_bytes).ok_or(Error::Truncated("u32")) }
fn r64(d: &[u8], o: usize) -> Result<u64, Error> { rd(d, o).map(u64::from_le_bytes).ok_or(Error::Truncated("u64")) }

#[derive(Debug, Clone)]
pub struct Symbol { pub name: String, pub value: usize, pub defined: bool, pub weak: bool, pub kind: u8 }

struct Rela { off: usize, ty: u32, sym: usize, addend: i64 }

impl<'a> Image<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        if data.get(..6) != Some(&[0x7f, b'E', b'L', b'F', 2, 1]) { return Err(Error::NotElf64); }
        let machine = r16(data, 18)?;
        if machine != 62 { return Err(Error::NotX86_64(machine)); }
        let ty = r16(data, 16)?;
        if ty != 3 { return Err(Error::NotSharedObject(ty)); }
        let (phoff, phent, phnum) = (r64(data, 32)? as usize, r16(data, 54)? as usize, r16(data, 56)? as usize);
        let (mut segs, mut dynseg, mut tls) = (Vec::new(), None, false);
        for i in 0..phnum {
            let p = phoff.checked_add(i * phent).ok_or(Error::Truncated("phdr"))?;
            let s = Segment {
                flags: r32(data, p + 4)?, off: r64(data, p + 8)? as usize, vaddr: r64(data, p + 16)? as usize,
                filesz: r64(data, p + 32)? as usize, memsz: r64(data, p + 40)? as usize,
            };
            match r32(data, p)? {
                PT_LOAD => {
                    let fits = s.off.checked_add(s.filesz).is_some_and(|e| e <= data.len());
                    if !fits || s.filesz > s.memsz || s.vaddr.checked_add(s.memsz).is_none() {
                        return Err(Error::Truncated("segment"));
                    }
                    segs.push(s)
                }
                PT_DYNAMIC => dynseg = Some(s),
                PT_TLS => tls = true,
                _ => {}
            }
        }
        let mut img = Image { data, segs, dynamic: Dynamic::default(), tls };
        let ds = dynseg.ok_or(Error::NoDynamic)?;
        let mut d = Dynamic::default();
        let mut at = ds.off;
        loop {
            let (tag, val) = (r64(data, at)?, r64(data, at + 8)? as usize);
            at += 16;
            match tag {
                0 => break,
                1 => d.needed.push(val),
                2 => d.pltrelsz = val,
                4 => d.hash = val,
                5 => d.strtab = val,
                6 => d.symtab = val,
                7 => d.rela = val,
                8 => d.relasz = val,
                10 => d.strsz = val,
                12 => d.init = val,
                14 => d.soname = Some(val),
                23 => d.jmprel = val,
                25 => d.init_array = val,
                27 => d.init_arraysz = val,
                35 | 0x6fffe001 => d.relrsz = val,
                36 | 0x6fffe000 => d.relr = val,
                0x6ffffef5 => d.gnu_hash = val,
                0x60000011 => d.aps2 = val,
                0x60000012 => d.aps2sz = val,
                // DT_ANDROID_REL: x86-64 only uses the form with addends.
                0x6000000f => return Err(Error::Unsupported { what: "packed relocations without addends, tag", value: tag }),
                _ => {}
            }
        }
        img.dynamic = d;
        Ok(img)
    }

    fn file_off(&self, vaddr: usize) -> Result<usize, Error> {
        self.segs.iter().find(|s| vaddr >= s.vaddr && vaddr < s.vaddr + s.filesz)
            .map(|s| vaddr - s.vaddr + s.off).ok_or(Error::Truncated("address outside the file"))
    }

    fn string(&self, idx: usize) -> Result<String, Error> {
        let start = self.file_off(self.dynamic.strtab.checked_add(idx).ok_or(Error::Truncated("string"))?)?;
        let tail = &self.data[start..];
        let end = tail.iter().position(|&b| b == 0).ok_or(Error::Truncated("string"))?;
        Ok(String::from_utf8_lossy(&tail[..end]).to_string())
    }

    pub fn needed(&self) -> Result<Vec<String>, Error> { self.dynamic.needed.iter().map(|&i| self.string(i)).collect() }
    pub fn soname(&self) -> Option<String> { self.dynamic.soname.and_then(|i| self.string(i).ok()) }
    pub fn has_tls(&self) -> bool { self.tls }

    fn symbol_count(&self) -> Result<usize, Error> {
        let d = &self.dynamic;
        if d.hash != 0 { return Ok(r32(self.data, self.file_off(d.hash)? + 4)? as usize); }
        if d.gnu_hash == 0 { return Ok(0); }
        let g = self.file_off(d.gnu_hash)?;
        let (nb, base, bloom) = (r32(self.data, g)? as usize, r32(self.data, g + 4)? as usize, r32(self.data, g + 8)? as usize);
        let buckets = g + 16 + bloom * 8;
        let chains = buckets + nb * 4;
        let mut last = 0;
        for i in 0..nb { last = last.max(r32(self.data, buckets + i * 4)? as usize); }
        if last < base { return Ok(base); }
        while r32(self.data, chains + (last - base) * 4)? & 1 == 0 { last += 1; }
        Ok(last + 1)
    }

    fn symbol(&self, i: usize) -> Result<Symbol, Error> {
        let o = self.file_off(self.dynamic.symtab)? + i * 24;
        let info = *self.data.get(o + 4).ok_or(Error::Truncated("symbol"))?;
        Ok(Symbol {
            name: self.string(r32(self.data, o)? as usize)?, value: r64(self.data, o + 8)? as usize,
            defined: r16(self.data, o + 6)? != 0, weak: info >> 4 == 2, kind: info & 15,
        })
    }

    /// Every dynamic symbol except the reserved null entry.
    pub fn symbols(&self) -> Result<Vec<Symbol>, Error> {
        // The GNU hash table only covers exports; imports sit below its first index.
        (1..self.symbol_count()?).map(|i| self.symbol(i)).collect()
    }

    pub fn imports(&self) -> Result<Vec<Symbol>, Error> {
        Ok(self.symbols()?.into_iter().filter(|s| !s.defined && !s.name.is_empty()).collect())
    }

    fn relas(&self) -> Result<Vec<Rela>, Error> {
        let d = &self.dynamic;
        let mut out = self.aps2()?;
        for (va, size) in [(d.rela, d.relasz), (d.jmprel, d.pltrelsz)] {
            if va == 0 || size == 0 { continue; }
            let o = self.file_off(va)?;
            for i in 0..size / 24 {
                let p = o + i * 24;
                let info = r64(self.data, p + 8)?;
                out.push(Rela { off: r64(self.data, p)? as usize, ty: info as u32, sym: (info >> 32) as usize, addend: r64(self.data, p + 16)? as i64 });
            }
        }
        Ok(out)
    }

    /// Android's packed relocations: "APS2", then signed LEB128 numbers in groups.
    fn aps2(&self) -> Result<Vec<Rela>, Error> {
        const BAD: Error = Error::Truncated("packed relocations");
        let d = &self.dynamic;
        let mut out = Vec::new();
        if d.aps2 == 0 { return Ok(out); }
        let o = self.file_off(d.aps2)?;
        let t = self.data.get(o..o.checked_add(d.aps2sz).ok_or(BAD)?).ok_or(BAD)?;
        if t.get(..4) != Some(b"APS2") { return Err(BAD); }
        let mut at = 4;
        let mut num = || -> Result<i64, Error> {
            let (mut v, mut shift) = (0i64, 0);
            loop {
                let b = *t.get(at).ok_or(BAD)?;
                at += 1;
                if shift < 64 { v |= ((b & 0x7f) as i64) << shift; }
                shift += 7;
                if b & 0x80 == 0 {
                    if shift < 64 && b & 0x40 != 0 { v |= -1i64 << shift; }
                    return Ok(v);
                }
            }
        };
        let total = num()? as usize;
        let mut off = num()? as usize;
        let (mut info, mut addend) = (0u64, 0i64);
        while out.len() < total {
            let (n, flags) = (num()? as usize, num()?);
            if n == 0 || n > total - out.len() { return Err(BAD); }
            let (same_info, same_delta, same_addend, has_addend) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0, flags & 8 != 0);
            let delta = if same_delta { num()? } else { 0 };
            if same_info { info = num()? as u64; }
            if has_addend && same_addend { addend = addend.wrapping_add(num()?); }
            if !has_addend { addend = 0; }
            for _ in 0..n {
                off = off.wrapping_add(if same_delta { delta } else { num()? } as usize);
                if !same_info { info = num()? as u64; }
                if has_addend && !same_addend { addend = addend.wrapping_add(num()?); }
                out.push(Rela { off, ty: info as u32, sym: (info >> 32) as usize, addend });
            }
        }
        Ok(out)
    }

    /// Addresses covered by the compact RELR table.
    fn relr(&self) -> Result<Vec<usize>, Error> {
        let d = &self.dynamic;
        let mut out = Vec::new();
        if d.relr == 0 { return Ok(out); }
        let o = self.file_off(d.relr)?;
        let mut base = 0usize;
        for i in 0..d.relrsz / 8 {
            let e = r64(self.data, o + i * 8)?;
            if e & 1 == 0 { out.push(e as usize); base = e as usize + 8; }
            else { for b in 0..63 { if e >> (b + 1) & 1 == 1 { out.push(base + b * 8); } } base += 63 * 8; }
        }
        Ok(out)
    }

    /// Map and relocate the library. Constructors are not run: call [`Library::init`].
    ///
    /// # Safety
    /// `resolve` must return addresses with the ABI the library expects.
    pub unsafe fn load<M: Memory>(&self, mem: &mut M, resolve: &dyn Fn(&str) -> Option<usize>) -> Result<Library, Error> {
        if self.tls { return Err(Error::TlsSegment); }
        let span = self.segs.iter().map(|s| s.vaddr + s.memsz).max().ok_or(Error::Truncated("no segments"))?;
        let span = span.checked_add(PAGE - 1).ok_or(Error::Truncated("span"))? & !(PAGE - 1);

        // Rights per 16 KiB page. Code and writable data must not meet in one page.
        let mut rights = alloc::vec![0u32; span / PAGE];
        for s in &self.segs {
            if s.memsz == 0 { continue; }
            for r in &mut rights[s.vaddr / PAGE..=(s.vaddr + s.memsz - 1) / PAGE] { *r |= s.flags; }
        }
        if let Some(i) = rights.iter().position(|r| r & 3 == 3) { return Err(Error::PageConflict { vaddr: (i * PAGE) as u64 }); }

        // Resolve before mapping, so a missing symbol leaves nothing behind.
        let relas = self.relas()?;
        let relr = self.relr()?;
        let mut missing: Vec<String> = Vec::new();
        for r in &relas {
            if !matches!(r.ty, 1 | 6 | 7 | 8) { return Err(Error::Unsupported { what: "relocation type", value: r.ty as u64 }); }
            if r.ty != 8 {
                let s = self.symbol(r.sym)?;
                if !s.defined && !s.weak && resolve(&s.name).is_none() && !missing.contains(&s.name) { missing.push(s.name); }
            }
            if r.off.checked_add(8).is_none_or(|e| e > span) { return Err(Error::Truncated("relocation target")); }
        }
        if relr.iter().any(|a| a.checked_add(8).is_none_or(|e| e > span)) { return Err(Error::Truncated("RELR target")); }
        if !missing.is_empty() { return Err(Error::Missing(missing)); }

        let base = mem.map(span).map_err(|code| Error::Memory { op: "map", code })?;
        for s in &self.segs {
            core::ptr::copy_nonoverlapping(self.data[s.off..].as_ptr(), base.add(s.vaddr), s.filesz);
        }
        let relr_count = relr.len();
        for a in relr {
            let p = base.add(a) as *mut u64;
            p.write_unaligned(p.read_unaligned().wrapping_add(base as u64));
        }
        for r in &relas {
            let v = if r.ty == 8 { (base as i64).wrapping_add(r.addend) as u64 } else {
                let s = self.symbol(r.sym)?;
                // A library's own definition wins, as with -Bsymbolic; a missing weak symbol is null.
                let a = if s.defined { base as usize + s.value } else { resolve(&s.name).unwrap_or(0) };
                if r.ty == 1 { (a as i64).wrapping_add(r.addend) as u64 } else { a as u64 }
            };
            (base.add(r.off) as *mut u64).write_unaligned(v);
        }
        let mut i = 0;
        while i < rights.len() {
            let start = i;
            while i < rights.len() && rights[i] == rights[start] { i += 1; }
            let prot = match rights[start] & 7 { f if f & 1 != 0 => Prot::RX, f if f & 2 != 0 => Prot::RW, _ => Prot::R };
            mem.protect(base.add(start * PAGE), (i - start) * PAGE, prot).map_err(|code| Error::Memory { op: "protect", code })?;
        }
        let relocations = relas.len() + relr_count;
        let exports = self.symbols()?.into_iter().filter(|s| s.defined).map(|s| (s.name, s.value)).collect();
        let d = &self.dynamic;
        Ok(Library { base, span, relocations, exports, init: d.init, init_array: d.init_array, init_count: d.init_arraysz / 8 })
    }
}

/// A mapped library. It stays mapped for the life of the process.
pub struct Library { pub base: *mut u8, pub span: usize, pub relocations: usize, exports: Vec<(String, usize)>, init: usize, init_array: usize, init_count: usize }

impl Library {
    /// Addresses of the library's own constructors, in the order they must run.
    pub fn constructors(&self) -> Vec<usize> {
        let first = (self.init != 0).then_some(self.base as usize + self.init);
        let rest = (0..self.init_count).map(|i| unsafe { (self.base.add(self.init_array) as *const usize).add(i).read() });
        first.into_iter().chain(rest.filter(|f| *f != 0 && *f != usize::MAX)).collect()
    }
    /// # Safety
    /// Runs the library's own constructors.
    pub unsafe fn init(&self) { for f in self.constructors() { core::mem::transmute::<usize, extern "C" fn()>(f)() } }
    pub fn symbol(&self, name: &str) -> Option<*mut u8> {
        self.exports.iter().find(|(n, _)| n == name).map(|(_, v)| unsafe { self.base.add(*v) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_garbage_and_wrong_architecture() {
        assert_eq!(Image::parse(b"hello").err(), Some(Error::NotElf64));
        let mut h = alloc::vec![0u8; 64];
        h[..6].copy_from_slice(&[0x7f, b'E', b'L', b'F', 2, 1]);
        h[18] = 183; // AArch64
        assert_eq!(Image::parse(&h).err(), Some(Error::NotX86_64(183)));
    }
}
