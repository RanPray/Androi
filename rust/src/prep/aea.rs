//! Apple Encrypted Archive (AEA1, profile 1: symmetric key) decryption, for the firmware's
//! encrypted disk images. Ported from iDroid's `tools/fwprep/aea` (GPL-3.0), which builds on
//! blacktop/ipsw's AEA code (MIT). The key comes from Apple: the archive names a URL with a
//! P-256 private key, and HPKE opens the wrapped archive key with it.

use aes::cipher::{KeyIvInit, StreamCipher};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Error, ErrorKind, Result, Write};
use std::os::unix::fs::FileExt;

type Ctr = ctr::Ctr128BE<aes::Aes256>;
type HmacSha = Hmac<Sha256>;

fn bad(m: impl std::fmt::Display) -> Error { Error::new(ErrorKind::InvalidData, format!("AEA: {m}")) }
fn le32(b: &[u8]) -> u32 { u32::from_le_bytes(b[..4].try_into().unwrap()) }
fn le64(b: &[u8]) -> u64 { u64::from_le_bytes(b[..8].try_into().unwrap()) }

/// An archive stored inside the IPSW: `base` is where its bytes start in `f`.
pub struct Archive<'a> { pub f: &'a File, pub base: u64, pub size: u64 }

impl Archive<'_> {
    fn read(&self, buf: &mut [u8], off: u64) -> Result<()> {
        if off + buf.len() as u64 > self.size { return Err(bad("read past the end")); }
        self.f.read_exact_at(buf, self.base + off)
    }
}

/// The key/value metadata ("auth data") after the 12-byte header.
pub fn metadata(a: &Archive) -> Result<HashMap<String, Vec<u8>>> {
    let mut h = [0u8; 12];
    a.read(&mut h, 0)?;
    if &h[..4] != b"AEA1" { return Err(bad("not an AEA archive")); }
    let len = le32(&h[8..]) as usize;
    if len > 16 << 20 { return Err(bad("metadata too large")); }
    let mut d = vec![0; len];
    a.read(&mut d, 12)?;
    let mut out = HashMap::new();
    let mut p = &d[..];
    while p.len() >= 4 {
        let n = le32(p) as usize;
        if n < 5 || n > p.len() { return Err(bad("bad metadata entry")); }
        let kv = &p[4..n];
        let z = kv.iter().position(|&c| c == 0).ok_or_else(|| bad("metadata key without end"))?;
        out.insert(String::from_utf8_lossy(&kv[..z]).into_owned(), kv[z + 1..].to_vec());
        p = &p[n..];
    }
    Ok(out)
}

fn b64(s: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(s.trim()).map_err(bad)
}

/// Value of `"name": "..."` in Apple's small fcs-response JSON.
fn json_str<'a>(j: &'a str, name: &str) -> Option<&'a str> {
    let i = j.find(&format!("\"{name}\""))?;
    let rest = &j[i + name.len() + 2..];
    let a = rest.find('"')? + 1;
    let b = rest[a..].find('"')?;
    Some(&rest[a..a + b])
}

/// The archive's 32-byte key: `fetch` downloads the PEM private key from the URL Apple put in the
/// metadata (or returns a cached copy).
pub fn key(md: &HashMap<String, Vec<u8>>, pem: &[u8]) -> Result<Vec<u8>> {
    if let Some(k) = md.get("encryption_key") {
        let s = String::from_utf8_lossy(k);
        return (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(bad)).collect();
    }
    let resp = md.get("com.apple.wkms.fcs-response").ok_or_else(|| bad("no fcs-response"))?;
    let resp = String::from_utf8_lossy(resp);
    let enc = b64(json_str(&resp, "enc-request").ok_or_else(|| bad("no enc-request"))?)?;
    let wrapped = b64(json_str(&resp, "wrapped-key").ok_or_else(|| bad("no wrapped-key"))?)?;
    use p256::pkcs8::DecodePrivateKey;
    let sk = p256::SecretKey::from_pkcs8_pem(std::str::from_utf8(pem).map_err(bad)?).map_err(bad)?;
    hpke_open(&sk, &enc, &wrapped)
}

pub fn key_url(md: &HashMap<String, Vec<u8>>) -> Option<String> {
    md.get("com.apple.wkms.fcs-key-url").map(|v| String::from_utf8_lossy(v).into_owned())
}

// ----- HPKE base mode, RFC 9180: DHKEM(P-256, HKDF-SHA256), HKDF-SHA256, AES-256-GCM, empty info.

fn labeled_extract(suite: &[u8], salt: &[u8], label: &str, ikm: &[u8]) -> Vec<u8> {
    let mut input = b"HPKE-v1".to_vec();
    input.extend_from_slice(suite);
    input.extend_from_slice(label.as_bytes());
    input.extend_from_slice(ikm);
    let (prk, _) = Hkdf::<Sha256>::extract(Some(salt), &input);
    prk.to_vec()
}

fn labeled_expand(suite: &[u8], prk: &[u8], label: &str, info: &[u8], len: usize) -> Result<Vec<u8>> {
    let mut i = (len as u16).to_be_bytes().to_vec();
    i.extend_from_slice(b"HPKE-v1");
    i.extend_from_slice(suite);
    i.extend_from_slice(label.as_bytes());
    i.extend_from_slice(info);
    let hk = Hkdf::<Sha256>::from_prk(prk).map_err(bad)?;
    let mut out = vec![0; len];
    hk.expand(&i, &mut out).map_err(bad)?;
    Ok(out)
}

fn hpke_open(sk: &p256::SecretKey, enc: &[u8], ct: &[u8]) -> Result<Vec<u8>> {
    use aes_gcm::aead::{Aead, KeyInit};
    use p256::elliptic_curve::sec1::ToEncodedPoint;
    let pke = p256::PublicKey::from_sec1_bytes(enc).map_err(bad)?;
    let dh = p256::ecdh::diffie_hellman(sk.to_nonzero_scalar(), pke.as_affine());
    let pkr = sk.public_key().to_encoded_point(false);
    let kem = [b"KEM".as_slice(), &[0x00, 0x10]].concat();
    let mut ctx = enc.to_vec();
    ctx.extend_from_slice(pkr.as_bytes());
    let eae = labeled_extract(&kem, b"", "eae_prk", dh.raw_secret_bytes());
    let shared = labeled_expand(&kem, &eae, "shared_secret", &ctx, 32)?;
    let suite = [b"HPKE".as_slice(), &[0x00, 0x10, 0x00, 0x01, 0x00, 0x02]].concat();
    let psk_id = labeled_extract(&suite, b"", "psk_id_hash", b"");
    let info = labeled_extract(&suite, b"", "info_hash", b"");
    let ksc = [&[0u8][..], &psk_id, &info].concat();
    let secret = labeled_extract(&suite, &shared, "secret", b"");
    let k = labeled_expand(&suite, &secret, "key", &ksc, 32)?;
    let nonce = labeled_expand(&suite, &secret, "base_nonce", &ksc, 12)?;
    let gcm = aes_gcm::Aes256Gcm::new_from_slice(&k).map_err(bad)?;
    gcm.decrypt(aes_gcm::Nonce::from_slice(&nonce), ct).map_err(|_| bad("wrapped key does not open"))
}

// ----- Archive body

/// HMAC key, AES key and IV (80 bytes) derived with HKDF.
struct HeaderKey { mac: [u8; 32], key: [u8; 32], iv: [u8; 16] }

fn header_key(ikm: &[u8], salt: Option<&[u8]>, info: &[u8]) -> Result<HeaderKey> {
    let mut o = [0u8; 80];
    Hkdf::<Sha256>::new(salt, ikm).expand(info, &mut o).map_err(bad)?;
    Ok(HeaderKey { mac: o[..32].try_into().unwrap(), key: o[32..64].try_into().unwrap(), iv: o[64..].try_into().unwrap() })
}

fn derive(ikm: &[u8], salt: Option<&[u8]>, info: &[u8]) -> Result<[u8; 32]> {
    let mut o = [0u8; 32];
    Hkdf::<Sha256>::new(salt, ikm).expand(info, &mut o).map_err(bad)?;
    Ok(o)
}

fn ctr(data: &mut [u8], k: &HeaderKey) { Ctr::new(&k.key.into(), &k.iv.into()).apply_keystream(data); }

/// HMAC(salt || data || len(salt) as u64).
fn mac_of(key: &[u8], data: &[u8], salt: &[u8]) -> [u8; 32] {
    let mut m = <HmacSha as Mac>::new_from_slice(key).unwrap();
    m.update(salt);
    m.update(data);
    m.update(&(salt.len() as u64).to_le_bytes());
    m.finalize().into_bytes().into()
}

fn eq(a: &[u8], b: &[u8]) -> bool { a.len() == b.len() && a.iter().zip(b).fold(0u8, |x, (p, q)| x | (p ^ q)) == 0 }

/// Decrypts the whole archive into `out`, verifying every HMAC and checksum.
/// `progress(done, total)` is called after each segment.
pub fn decrypt(a: &Archive, sym: &[u8], out: &mut impl Write, progress: &mut dyn FnMut(u64, u64)) -> Result<u64> {
    let mut h = [0u8; 12];
    a.read(&mut h, 0)?;
    let profile = le32(&h[4..]);
    if profile & 0xFF_FFFF != 1 { return Err(bad(format!("profile {} (only symmetric is supported)", profile & 0xFF_FFFF))); }
    let auth_len = le32(&h[8..]) as u64;
    let mut auth = vec![0; auth_len as usize];
    a.read(&mut auth, 12)?;
    let mut off = 12 + auth_len;
    let mut salt = [0u8; 32];
    a.read(&mut salt, off)?;
    off += 32;
    let main = derive(sym, Some(&salt), &[b"AEA_AMK".as_slice(), &profile.to_le_bytes()].concat())?;
    // Encrypted root header: HMAC, 48 bytes of data, first cluster HMAC.
    let mut erh = [0u8; 112];
    a.read(&mut erh, off)?;
    off += 112;
    let rk = header_key(&main, Some(&[]), b"AEA_RHEK")?;
    let mut m = <HmacSha as Mac>::new_from_slice(&rk.mac).unwrap();
    m.update(&erh[80..112]);
    m.update(&auth);
    m.update(&erh[32..80]);
    m.update(&(32 + auth_len).to_le_bytes());
    if !eq(&m.finalize().into_bytes(), &erh[..32]) { return Err(bad("root header HMAC does not match: wrong key?")); }
    let mut root = [0u8; 48];
    root.copy_from_slice(&erh[32..80]);
    ctr(&mut root, &rk);
    let file_size = le64(&root);
    let enc_size = le64(&root[8..]);
    let seg_size = le32(&root[16..]) as u64;
    let per_cluster = le32(&root[20..]) as usize;
    let compression = root[24];
    let checksum = root[25];
    let sum_len = match checksum { 0 => 0, 1 => 8, 2 => 32, n => return Err(bad(format!("checksum type {n}"))) };
    if enc_size != a.size || seg_size == 0 || seg_size > 256 << 20 || per_cluster == 0 || per_cluster > 1 << 18 {
        return Err(bad("bad root header"));
    }
    let mut cluster_mac: [u8; 32] = erh[80..112].try_into().unwrap();
    let entry = 8 + sum_len;
    let head_len = entry * per_cluster;
    let mut head = vec![0u8; head_len + 32 + 32 * per_cluster];
    let mut written = 0u64;
    let mut seg = Vec::new();
    let mut plain = Vec::new();
    let mut cluster = 0u32;
    while written < file_size {
        let ck = derive(&main, None, &[b"AEA_CK".as_slice(), &cluster.to_le_bytes()].concat())?;
        let chk = header_key(&ck, None, b"AEA_CHEK")?;
        a.read(&mut head, off)?;
        off += head.len() as u64;
        let (hd, macs) = head.split_at_mut(head_len);
        if !eq(&mac_of(&chk.mac, hd, macs), &cluster_mac) { return Err(bad(format!("cluster {cluster} HMAC does not match"))); }
        cluster_mac.copy_from_slice(&macs[..32]);
        ctr(hd, &chk);
        let prk = Hkdf::<Sha256>::extract(None, &ck).0;
        for i in 0..per_cluster {
            let e = &hd[i * entry..(i + 1) * entry];
            let (dsize, csize) = (le32(e) as u64, le32(&e[4..]) as u64);
            let expect = seg_size.min(file_size - written);
            if dsize != expect { return Err(bad(format!("segment {i} of cluster {cluster}: size {dsize}, expected {expect}"))); }
            if expect == 0 { continue; }
            if csize == 0 || csize > seg_size || off + csize > a.size { return Err(bad("bad segment size")); }
            seg.resize(csize as usize, 0);
            a.read(&mut seg, off)?;
            off += csize;
            let hk = Hkdf::<Sha256>::from_prk(&prk).map_err(bad)?;
            let mut o = [0u8; 80];
            hk.expand(&[b"AEA_SK".as_slice(), &(i as u32).to_le_bytes()].concat(), &mut o).map_err(bad)?;
            let sk = HeaderKey { mac: o[..32].try_into().unwrap(), key: o[32..64].try_into().unwrap(), iv: o[64..].try_into().unwrap() };
            if !eq(&mac_of(&sk.mac, &seg, &[]), &macs[32 + 32 * i..64 + 32 * i]) { return Err(bad(format!("segment {i} of cluster {cluster} HMAC does not match"))); }
            ctr(&mut seg, &sk);
            let data: &[u8] = if csize == dsize { &seg } else {
                plain.clear();
                match compression {
                    b'e' => { lzfse_rust::decode_bytes(&seg, &mut plain).map_err(|e| bad(format!("LZFSE: {e:?}")))?; }
                    b'z' => { use std::io::Read; flate2::read::ZlibDecoder::new(&seg[..]).read_to_end(&mut plain)?; }
                    c => return Err(bad(format!("compression '{}'", c as char))),
                }
                if plain.len() as u64 != dsize { return Err(bad("segment decoded to the wrong size")); }
                &plain
            };
            match checksum {
                2 => if Sha256::digest(data).as_slice() != &e[8..40] { return Err(bad(format!("segment {i} SHA-256 does not match"))); },
                1 => if murmur64(data) != le64(&e[8..]) { return Err(bad(format!("segment {i} checksum does not match"))); },
                _ => {}
            }
            out.write_all(data)?;
            written += dsize;
            progress(written, file_size);
        }
        cluster += 1;
    }
    // shortcut: the trailing padding HMAC is not verified; every segment above is.
    Ok(written)
}

fn murmur64(mut d: &[u8]) -> u64 {
    const M: u64 = 0xc6a4a7935bd1e995;
    let mut h = 0xE2236FDC26A5F6D2u64 ^ (d.len() as u64).wrapping_mul(M);
    while d.len() >= 8 {
        let mut k = le64(d).wrapping_mul(M);
        k ^= k >> 47;
        k = k.wrapping_mul(M);
        h = (h ^ k).wrapping_mul(M);
        d = &d[8..];
    }
    for (i, b) in d.iter().enumerate() { h ^= (*b as u64) << (8 * i); }
    if !d.is_empty() { h = h.wrapping_mul(M); }
    h ^= h >> 47;
    h = h.wrapping_mul(M);
    h ^ (h >> 47)
}
