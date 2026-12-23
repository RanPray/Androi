//! Read-only APFS reader and extractor for the firmware's disk images.
//! Ported from blacktop/go-apfs `reader.go` (Apache-2.0) as patched and used by iDroid's fwprep
//! (GPL-3.0): one volume, 4 KiB blocks, sealed volumes, decmpfs (zlib, LZFSE, LZVN-in-LZFSE, and
//! LZBITMAP from Bergamota).

use std::collections::HashMap;
use std::fs;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::Path;

const BS: u64 = 4096;
const MAX_DEPTH: usize = 32;
const CHUNK: u64 = 65536;

const T_INODE: u64 = 3;
const T_XATTR: u64 = 4;
const T_EXTENT: u64 = 8;
const T_DIR: u64 = 9;
const OBJ_ID_MASK: u64 = 0x0fff_ffff_ffff_ffff;
const NODE_ROOT: u16 = 1;
const NODE_LEAF: u16 = 2;
const NODE_FIXED: u16 = 4;
const NODE_HASHED: u16 = 8;
const NODE_NOHEADER: u16 = 16;
const ROOT_DIR: u64 = 2;

fn bad(m: impl std::fmt::Display) -> Error { Error::new(ErrorKind::InvalidData, format!("APFS: {m}")) }
fn le16(b: &[u8]) -> u16 { u16::from_le_bytes([b[0], b[1]]) }
fn le32(b: &[u8]) -> u32 { u32::from_le_bytes(b[..4].try_into().unwrap()) }
fn le64(b: &[u8]) -> u64 { u64::from_le_bytes(b[..8].try_into().unwrap()) }

/// Fletcher-64 over the block after its checksum field.
fn checksum_ok(b: &[u8]) -> bool {
    let m = 0xFFFF_FFFFu64;
    let (mut s1, mut s2) = (0u64, 0u64);
    for w in b[8..].chunks_exact(4) {
        s1 = (s1 + le32(w) as u64) % m;
        s2 = (s2 + s1) % m;
    }
    let c1 = m - ((s1 + s2) % m);
    let c2 = m - ((s1 + c1) % m);
    le64(b) == (c2 << 32) | c1
}

/// Where the image's bytes are: a file and the offset of block 0 inside it.
pub struct Source { pub f: fs::File, pub base: u64, pub size: u64 }

struct Rec { key: Vec<u8>, val: Vec<u8> }
impl Rec {
    fn oid(&self) -> u64 { le64(&self.key) & OBJ_ID_MASK }
    fn kind(&self) -> u64 { le64(&self.key) >> 60 }
}

struct Node { flags: u16, level: u16, recs: Vec<Rec> }

/// The hashes that a sealed volume's integrity metadata names: SHA-256, and SHA3-256 as iOS 27's have it (iDroid's go-apfs.patch, GPL-3.0).
fn digest(kind: u32, b: &[u8]) -> Option<Vec<u8>> {
    use sha3::Digest;
    match kind { 1 => Some(sha2::Sha256::digest(b).to_vec()), 0x106 => Some(sha3::Sha3_256::digest(b).to_vec()), _ => None }
}

pub struct Reader {
    src: Source,
    blocks: u64,
    omap: u64,
    xid: u64,
    root_oid: u64,
    root: u64,
    extent_root: u64,
    sealed: bool,
    /// How a sealed volume hashes its nodes: see digest.
    hash: u32,
    /// Regular files in the volume, for progress.
    pub files: u64,
    cache: HashMap<u64, std::rc::Rc<Vec<u8>>>,
}

pub enum Kind { Dir, File, Link, Other }

impl Reader {
    pub fn open(src: Source) -> Result<Reader> {
        let blocks = src.size / BS;
        let mut r = Reader { src, blocks, omap: 0, xid: 0, root_oid: 0, root: 0, extent_root: 0, sealed: false, hash: 1, files: 0, cache: HashMap::new() };
        let mut nx = r.raw(0)?;
        if &nx[32..36] != b"NXSB" || le32(&nx[36..]) as u64 != BS { return Err(bad("not an APFS container with 4 KiB blocks")); }
        // Newest valid superblock in the checkpoint area.
        let (count, base) = (le32(&nx[104..]) as u64, le64(&nx[112..]));
        if count > 4096 || base > blocks || count > blocks - base { return Err(bad("bad checkpoint area")); }
        let mut latest = le64(&nx[16..]);
        for i in 0..count {
            let c = r.raw(base + i)?;
            if &c[32..36] == b"NXSB" && le64(&c[16..]) > latest && checksum_ok(&c) { latest = le64(&c[16..]); nx = c; }
        }
        let total = le64(&nx[40..]);
        if total == 0 || total > blocks { return Err(bad("container larger than its image")); }
        r.blocks = total;
        let vols: Vec<u64> = (0..100).map(|i| le64(&nx[184 + i * 8..])).filter(|&v| v != 0).collect();
        if vols.len() != 1 { return Err(bad(format!("expected one volume, found {}", vols.len()))); }
        let cmap = r.block(le64(&nx[160..]))?;
        let vaddr = r.mapping(le64(&cmap[48..]), vols[0], latest)?;
        let vol = r.block(vaddr)?;
        if &vol[32..36] != b"APSB" { return Err(bad("bad volume superblock")); }
        let om = r.block(le64(&vol[128..]))?;
        r.omap = le64(&om[48..]);
        r.xid = le64(&om[16..]);
        r.root_oid = le64(&vol[136..]);
        r.extent_root = le64(&vol[1032..]);
        r.sealed = le64(&vol[56..]) & 0x20 != 0;
        r.files = le64(&vol[184..]);
        r.root = r.mapping(r.omap, r.root_oid, r.xid)?;
        let integrity = le64(&vol[1024..]);
        if r.sealed && integrity != 0 {
            let at = r.mapping(r.omap, integrity, r.xid)?;
            r.hash = le32(&r.block(at)?[40..]);
        }
        Ok(r)
    }

    fn raw(&self, addr: u64) -> Result<Vec<u8>> {
        let mut b = vec![0; BS as usize];
        self.src.f.read_exact_at(&mut b, self.src.base + addr * BS)?;
        Ok(b)
    }

    fn load(&mut self, addr: u64, headerless_ok: bool) -> Result<std::rc::Rc<Vec<u8>>> {
        if addr >= self.blocks { return Err(bad("block outside image")); }
        if let Some(b) = self.cache.get(&addr) { return Ok(b.clone()); }
        let b = self.raw(addr)?;
        if !checksum_ok(&b) && !(headerless_ok && b[..32].iter().all(|&x| x == 0) && le16(&b[32..]) & NODE_NOHEADER != 0) {
            return Err(bad(format!("checksum mismatch at block {addr:#x}")));
        }
        // shortcut: the cache is dropped whole when it fills; an LRU would keep hot index nodes.
        if self.cache.len() >= 8192 { self.cache.clear(); }
        let b = std::rc::Rc::new(b);
        self.cache.insert(addr, b.clone());
        Ok(b)
    }
    fn block(&mut self, addr: u64) -> Result<std::rc::Rc<Vec<u8>>> { self.load(addr, false) }

    fn node(d: &[u8]) -> Result<Node> {
        let flags = le16(&d[32..]);
        let level = le16(&d[34..]);
        let count = le32(&d[36..]) as usize;
        let (toff, tlen) = (le16(&d[40..]) as usize, le16(&d[42..]) as usize);
        let fixed = flags & NODE_FIXED != 0;
        let stride = if fixed { 4 } else { 8 };
        let kbase = 56 + tlen;
        let vend = BS as usize - if flags & NODE_ROOT != 0 { 40 } else { 0 };
        if count > 1024 || (level == 0) != (flags & NODE_LEAF != 0) || level as usize >= MAX_DEPTH || toff + count * stride > tlen || kbase > vend {
            return Err(bad("bad node"));
        }
        let mut recs = Vec::with_capacity(count);
        for i in 0..count {
            let l = 56 + toff + i * stride;
            let ko = le16(&d[l..]) as usize;
            let (ks, vo, vs) = if fixed { (16, le16(&d[l + 2..]) as usize, if level > 0 { 8 } else { 16 }) } else { (le16(&d[l + 2..]) as usize, le16(&d[l + 4..]) as usize, le16(&d[l + 6..]) as usize) };
            if ks < 8 || ko + ks > vend - kbase || vo > vend - kbase || vs > vo { return Err(bad("bad record bounds")); }
            recs.push(Rec { key: d[kbase + ko..kbase + ko + ks].to_vec(), val: d[vend - vo..vend - vo + vs].to_vec() });
        }
        Ok(Node { flags, level, recs })
    }

    /// Object map lookup: virtual object id to physical block.
    fn mapping(&mut self, mut root: u64, oid: u64, xid: u64) -> Result<u64> {
        for _ in 0..MAX_DEPTH {
            let d = self.block(root)?;
            let n = Self::node(&d)?;
            let mut sel = None;
            for (i, r) in n.recs.iter().enumerate() {
                if r.key.len() < 16 || r.val.len() < 8 { return Err(bad("short mapping")); }
                let (o, x) = (le64(&r.key), le64(&r.key[8..]));
                if o > oid || (o == oid && x > xid) { break; }
                sel = Some(i);
            }
            let r = &n.recs[sel.ok_or_else(|| bad(format!("no mapping for {oid:#x}")))?];
            if n.level == 0 {
                if r.val.len() < 16 || le64(&r.key) != oid || le32(&r.val) & 1 != 0 { return Err(bad("deleted mapping")); }
                return Ok(le64(&r.val[8..]));
            }
            root = le64(&r.val);
        }
        Err(bad("map too deep"))
    }

    fn records(&mut self, oid: u64, physical: bool) -> Result<Vec<Rec>> {
        let root = if physical { self.extent_root } else { self.root };
        let mut out = Vec::new();
        self.collect(&mut out, root, oid, physical, 0, None)?;
        Ok(out)
    }

    fn collect(&mut self, out: &mut Vec<Rec>, addr: u64, oid: u64, physical: bool, depth: usize, hash: Option<Vec<u8>>) -> Result<()> {
        if depth >= MAX_DEPTH { return Err(bad("tree too deep")); }
        let d = self.load(addr, self.sealed)?;
        if let Some(h) = hash {
            let is = digest(self.hash, &d).ok_or_else(|| bad(format!("unknown hash {:#x}", self.hash)))?;
            if h.get(..is.len()) != Some(&is[..]) { return Err(bad(format!("sealed child hash mismatch at block {addr:#x} (hash {}, {} bytes)", self.hash, h.len()))); }
        }
        let n = Self::node(&d)?;
        let tid = |r: &Rec| if physical { le64(&r.key) } else { r.oid() };
        if n.level == 0 {
            out.extend(n.recs.into_iter().filter(|r| tid(r) == oid));
            return Ok(());
        }
        for i in 0..n.recs.len() {
            let lo = tid(&n.recs[i]);
            let hi = n.recs.get(i + 1).map_or(u64::MAX, &tid);
            if oid < lo || oid > hi { continue; }
            let r = &n.recs[i];
            let mut child = le64(&r.val);
            let mut ch = None;
            if !physical {
                if n.flags & NODE_HASHED != 0 {
                    if r.val.len() < 40 { return Err(bad("bad sealed child")); }
                    child += self.root_oid;
                    ch = Some(r.val[8..].to_vec());
                }
                child = self.mapping(self.omap, child, self.xid)?;
            }
            self.collect(out, child, oid, physical, depth + 1, ch)?;
        }
        Ok(())
    }

    /// Directory entries: (name, inode id, kind).
    pub fn dir(&mut self, id: u64) -> Result<Vec<(String, u64, Kind)>> {
        let mut out = Vec::new();
        for r in self.records(id, false)? {
            if r.kind() != T_DIR { continue; }
            if r.key.len() < 12 || r.val.len() < 18 { return Err(bad("short directory record")); }
            let len = (le32(&r.key[8..]) & 0x3ff) as usize;
            if len > r.key.len() - 12 { return Err(bad("bad name length")); }
            let mut name = &r.key[12..12 + len];
            if name.last() == Some(&0) { name = &name[..name.len() - 1]; }
            let name = String::from_utf8_lossy(name).into_owned();
            if name.is_empty() || name == "." || name == ".." || name.contains('/') { return Err(bad(format!("unsafe name {name:?}"))); }
            let kind = match le16(&r.val[16..]) & 0xf { 4 => Kind::Dir, 8 => Kind::File, 10 => Kind::Link, _ => Kind::Other };
            out.push((name, le64(&r.val), kind));
        }
        Ok(out)
    }

    fn extents(&mut self, id: u64) -> Result<Vec<(u64, u64, u64)>> {
        let physical = self.extent_root != 0;
        let mut out = Vec::new();
        for r in self.records(id, physical)? {
            if !physical && r.kind() != T_EXTENT { continue; }
            if r.key.len() < 16 || r.val.len() < 16 { return Err(bad("short extent")); }
            out.push((le64(&r.key[8..]), le64(&r.val[8..]), le64(&r.val) & 0x00ff_ffff_ffff_ffff));
        }
        out.sort();
        Ok(out)
    }

    /// Reads `size` bytes of a file made of extents (logical, physical block, length).
    fn read_extents(&self, ext: &[(u64, u64, u64)], size: u64, off: u64, buf: &mut [u8]) -> Result<()> {
        let mut done = 0usize;
        let mut pos = off;
        let want = (buf.len() as u64).min(size.saturating_sub(off)) as usize;
        for &(lo, phys, len) in ext {
            if done == want { break; }
            if pos >= lo + len || pos < lo { continue; }
            let within = pos - lo;
            let n = ((len - within) as usize).min(want - done);
            if phys == 0 { buf[done..done + n].fill(0); } else {
                if phys >= self.blocks { return Err(bad("extent outside image")); }
                self.src.f.read_exact_at(&mut buf[done..done + n], self.src.base + phys * BS + within)?;
            }
            done += n;
            pos += n as u64;
        }
        if done < want { return Err(bad("file shorter than its extents say")); }
        Ok(())
    }

    fn xattrs(recs: &[Rec]) -> Result<Vec<(String, u16, Vec<u8>)>> {
        let mut out = Vec::new();
        for r in recs.iter().filter(|r| r.kind() == T_XATTR) {
            if r.key.len() < 10 || r.val.len() < 4 { return Err(bad("short xattr")); }
            let nl = le16(&r.key[8..]) as usize;
            let size = le16(&r.val[2..]) as usize;
            if nl > r.key.len() - 10 || size > r.val.len() - 4 { return Err(bad("bad xattr")); }
            let name = String::from_utf8_lossy(&r.key[10..10 + nl]).trim_end_matches('\0').to_string();
            out.push((name, le16(&r.val), r.val[4..4 + size].to_vec()));
        }
        Ok(out)
    }

    /// Value of an xattr stored inline or as its own stream.
    fn xattr_value(&mut self, flags: u16, data: &[u8], limit: u64) -> Result<Vec<u8>> {
        if flags & 2 != 0 { return Ok(data.to_vec()); }
        if flags & 1 == 0 || data.len() < 48 { return Err(bad("xattr without data")); }
        let (sid, size) = (le64(data), le64(&data[8..]));
        if size > limit { return Err(bad("xattr too large")); }
        let ext = self.extents(sid)?;
        let mut v = vec![0; size as usize];
        self.read_extents(&ext, size, 0, &mut v)?;
        Ok(v)
    }

    pub fn readlink(&mut self, id: u64) -> Result<String> {
        let recs = self.records(id, false)?;
        for (name, fl, d) in Self::xattrs(&recs)? {
            if name == "com.apple.fs.symlink" {
                let v = self.xattr_value(fl, &d, 4096)?;
                return Ok(String::from_utf8_lossy(v.strip_suffix(&[0]).unwrap_or(&v)).into_owned());
            }
        }
        Err(bad(format!("inode {id} is not a link")))
    }

    /// Writes the file's contents to `out`; returns its permission bits and its own extended
    /// attributes (not those APFS stores the file with).
    pub fn copy_file(&mut self, id: u64, out: &mut impl Write) -> Result<(u32, Vec<(String, Vec<u8>)>)> {
        let recs = self.records(id, false)?;
        let inode = recs.iter().find(|r| r.kind() == T_INODE).map(|r| r.val.clone()).ok_or_else(|| bad("file without inode"))?;
        if inode.len() < 92 { return Err(bad("short inode")); }
        let mode = le16(&inode[80..]) as u32 & 0o7777;
        let xa = Self::xattrs(&recs)?;
        let mut own = Vec::new();
        for (name, fl, d) in &xa {
            if matches!(name.as_str(), "com.apple.decmpfs" | "com.apple.ResourceFork" | "com.apple.fs.symlink") { continue; }
            own.push((name.clone(), self.xattr_value(*fl, d, 16 << 20)?));
        }
        if let Some((_, fl, d)) = xa.iter().find(|x| x.0 == "com.apple.decmpfs") {
            let header = self.xattr_value(*fl, d, 64 << 20)?;
            let fork = xa.iter().find(|x| x.0 == "com.apple.ResourceFork").map(|x| (x.1, x.2.clone()));
            self.decompress(&header, fork, out)?;
            return Ok((mode, own));
        }
        let size = dstream_size(&inode)?;
        let private = le64(&inode[8..]);
        let mut ext: Vec<_> = recs.iter().filter(|r| r.kind() == T_EXTENT && r.key.len() >= 16 && r.val.len() >= 16)
            .map(|r| (le64(&r.key[8..]), le64(&r.val[8..]), le64(&r.val) & 0x00ff_ffff_ffff_ffff)).collect();
        if size > 0 && (private != id || (ext.is_empty() && self.extent_root != 0)) { ext = self.extents(private)?; }
        ext.sort();
        let mut buf = vec![0u8; 1 << 20];
        let mut off = 0;
        while off < size {
            let n = (size - off).min(buf.len() as u64) as usize;
            self.read_extents(&ext, size, off, &mut buf[..n])?;
            out.write_all(&buf[..n])?;
            off += n as u64;
        }
        Ok((mode, own))
    }

    fn decompress(&mut self, h: &[u8], fork: Option<(u16, Vec<u8>)>, out: &mut impl Write) -> Result<()> {
        if h.len() < 16 || le32(h) != 0x636d_7066 { return Err(bad("bad decmpfs header")); }
        let (method, size) = (le32(&h[4..]), le64(&h[8..]));
        let data = &h[16..];
        // Inline methods: 1 and 9 uncompressed, 3 zlib, 7 LZVN, 11 LZFSE, 13 LZBITMAP.
        match method {
            // Plain data, sometimes after a one-byte marker (0xcc for method 9).
            1 | 9 => { out.write_all(if data.len() as u64 == size + 1 { &data[1..] } else { data })?; return Ok(()); }
            3 | 7 | 11 | 13 => { let v = decode_block(data, size as usize, method + 1)?; out.write_all(&v)?; return Ok(()); }
            _ => {}
        }
        let (fl, fd) = fork.ok_or_else(|| bad(format!("decmpfs method {method} without resource fork, header {:02x?}", &h[..h.len().min(24)])))?;
        if fl & 1 == 0 || fd.len() < 48 { return Err(bad("embedded resource fork")); }
        let (sid, fsize) = (le64(&fd), le64(&fd[8..]));
        let ext = self.extents(sid)?;
        let count = size.div_ceil(CHUNK);
        // Chunk table: (offset in fork, length).
        let chunks: Vec<(u64, u64)> = match method {
            4 => {
                let mut hd = [0u8; 16];
                self.read_extents(&ext, fsize, 0, &mut hd)?;
                let base = u32::from_be_bytes(hd[..4].try_into().unwrap()) as u64;
                let mut t = vec![0u8; 8 + count as usize * 8];
                self.read_extents(&ext, fsize, base, &mut t)?;
                if le32(&t[4..]) as u64 != count { return Err(bad("bad zlib chunk table")); }
                (0..count as usize).map(|i| (base + 4 + le32(&t[8 + i * 8..]) as u64, le32(&t[12 + i * 8..]) as u64)).collect()
            }
            8 | 12 | 14 => {
                let mut t = vec![0u8; (count as usize + 1) * 4];
                self.read_extents(&ext, fsize, 0, &mut t)?;
                (0..count as usize).map(|i| (le32(&t[i * 4..]) as u64, (le32(&t[i * 4 + 4..]) - le32(&t[i * 4..])) as u64)).collect()
            }
            m => return Err(bad(format!("decmpfs method {m}"))),
        };
        let mut enc = Vec::new();
        for (i, (o, l)) in chunks.into_iter().enumerate() {
            if l > CHUNK + 1 { return Err(bad("bad chunk")); }
            enc.resize(l as usize, 0);
            self.read_extents(&ext, fsize, o, &mut enc)?;
            let want = CHUNK.min(size - i as u64 * CHUNK) as usize;
            out.write_all(&decode_block(&enc, want, method)?)?;
        }
        Ok(())
    }

    /// Extracts the whole volume under `dest`. `progress(files, bytes)` is called as it goes.
    pub fn extract(&mut self, dest: &Path, skip: &dyn Fn(&str) -> bool, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
        let (mut files, mut bytes) = (0u64, 0u64);
        let mut seen: HashMap<u64, std::path::PathBuf> = HashMap::new();
        let mut stack = vec![(ROOT_DIR, String::new())];
        fs::create_dir_all(dest)?;
        while let Some((id, rel)) = stack.pop() {
            for (name, child, kind) in self.dir(id)? {
                let path = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
                if skip(&path) { continue; }
                let target = dest.join(&path);
                match kind {
                    Kind::Dir => { fs::create_dir_all(&target)?; stack.push((child, path)); }
                    Kind::Link => {
                        let to = self.readlink(child)?;
                        let _ = fs::remove_file(&target);
                        std::os::unix::fs::symlink(to, &target)?;
                    }
                    Kind::File => {
                        // Hard links: the same inode under another name becomes a hard link too. Android
                        // refuses hard links to apps (SELinux), so there the file is copied again.
                        let again = seen.get(&child).cloned();
                        if let Some(first) = &again {
                            let _ = fs::remove_file(&target);
                            if fs::hard_link(first, &target).is_ok() { continue; }
                        }
                        let mut f = std::io::BufWriter::with_capacity(1 << 20, fs::File::create(&target)?);
                        let (mode, attrs) = self.copy_file(child, &mut f).map_err(|e| bad(format!("{path}: {e}")))?;
                        let f = f.into_inner().map_err(|e| e.into_error())?;
                        bytes += f.metadata()?.len();
                        fs::set_permissions(&target, fs::Permissions::from_mode(mode))?;
                        // Extended attributes (code signatures of data files, ...) beside the tree,
                        // where androk reads them: an Android file system keeps only small ones.
                        for (name, value) in attrs {
                            let at = dest.join(XATTR_DIR).join(&path).join(name.replace('/', "%2F"));
                            fs::create_dir_all(at.parent().unwrap())?;
                            fs::write(at, value)?;
                        }
                        // A copy of a hard link is not a new file: `files` stays within the volume's count.
                        if again.is_none() {
                            seen.insert(child, target);
                            files += 1;
                            if files % 64 == 0 { progress(files, bytes); }
                        }
                    }
                    Kind::Other => {} // device nodes, sockets and FIFOs are made at boot, not shipped
                }
            }
        }
        progress(files, bytes);
        Ok(())
    }
}

/// Where a volume's extended attributes are kept: `<volume>/.androk-xattr/<file's path>/<name>`.
pub const XATTR_DIR: &str = ".androk-xattr";

fn dstream_size(inode: &[u8]) -> Result<u64> {
    let mut size = le64(&inode[84..]);
    if inode.len() == 92 { return Ok(size); }
    if inode.len() < 96 { return Err(bad("short inode")); }
    let n = le16(&inode[92..]) as usize;
    let mut pos = 96 + n * 4;
    for i in 0..n {
        let len = le16(&inode[98 + i * 4..]) as usize;
        if pos + len > inode.len() { return Err(bad("bad inode fields")); }
        if inode[96 + i * 4] == 8 { size = le64(&inode[pos..]); }
        pos += (len + 7) & !7;
    }
    Ok(size)
}

/// One decmpfs block. `method` is the resource-fork method: 4 zlib, 8 LZVN, 12 LZFSE, 14 LZBITMAP.
fn decode_block(d: &[u8], size: usize, method: u32) -> Result<Vec<u8>> {
    if d.is_empty() { return Err(bad("empty block")); }
    let stored = match method { 4 => d[0] & 0xf == 0xf, 8 => d[0] == 6, 12 => d[0] != 0x62, 14 => d[0] == 0xff || d[0] == 0x06, _ => false };
    if stored {
        if d.len() - 1 != size { return Err(bad("stored block size")); }
        return Ok(d[1..].to_vec());
    }
    let mut out = Vec::with_capacity(size);
    match method {
        4 => { flate2::read::ZlibDecoder::new(d).read_to_end(&mut out)?; }
        12 => { lzfse_rust::decode_bytes(d, &mut out).map_err(|e| bad(format!("LZFSE: {e:?}")))?; }
        8 => {
            // Raw LZVN: wrap it in an LZFSE "bvxn" block so the LZFSE decoder takes it.
            let mut w = b"bvxn".to_vec();
            w.extend_from_slice(&(size as u32).to_le_bytes());
            w.extend_from_slice(&(d.len() as u32).to_le_bytes());
            w.extend_from_slice(d);
            w.extend_from_slice(b"bvx$");
            lzfse_rust::decode_bytes(&w, &mut out).map_err(|e| bad(format!("LZVN: {e:?}")))?;
        }
        14 => out = super::lzbitmap::decode(d, size)?,
        m => return Err(bad(format!("block compression {m}"))),
    }
    if out.len() != size { return Err(bad("block decoded to the wrong size")); }
    Ok(out)
}

#[test]
fn seal_hashes() {
    assert_eq!(digest(1, b"").unwrap()[..4], [0xE3, 0xB0, 0xC4, 0x42]);
    assert_eq!(digest(0x106, b"").unwrap()[..4], [0xA7, 0xFF, 0xC6, 0xF8]);
    assert!(digest(2, b"").is_none());
}
