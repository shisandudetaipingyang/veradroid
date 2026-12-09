// SPDX-License-Identifier: GPL-3.0-or-later
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
#[derive(Debug, Clone)]
pub struct ComponentEntry { pub kind: String, pub name: String, pub process: String }
#[derive(Debug, Clone)]
pub struct ApkReport {
    pub package: String, pub version_code: u32, pub version_name: String,
    pub dex_count: usize, pub dex_bytes: u64, pub components: Vec<ComponentEntry>,
}
#[inline] fn u16_le(b: &[u8], off: usize) -> Result<u16, String> { b.get(off..off + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(|| "EOF u16".into()) }
#[inline] fn u32_le(b: &[u8], off: usize) -> Result<u32, String> { b.get(off..off + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(|| "EOF u32".into()) }
#[inline] fn i32_le(b: &[u8], off: usize) -> Result<i32, String> { u32_le(b, off).map(|v| v as i32) }
struct BitReader<'a> { data: &'a [u8], pos: usize, buf: u64, cnt: u8 }
impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self { Self { data, pos: 0, buf: 0, cnt: 0 } }
    #[inline(always)] fn fill(&mut self) {
        while self.cnt <= 56 && self.pos < self.data.len() {
            self.buf |= (self.data[self.pos] as u64) << self.cnt;
            self.pos += 1; self.cnt += 8;
        }
    }
    #[inline(always)] fn read_bits(&mut self, n: u8) -> Result<u32, String> {
        if n == 0 { return Ok(0); }
        self.fill();
        if self.cnt < n { return Err("inflate: truncated".into()); }
        let v = (self.buf & ((1u64 << n) - 1)) as u32;
        self.buf >>= n; self.cnt -= n; Ok(v)
    }
}
struct HuffTable { fast: [u32; 512], counts: [u16; 16], symbols: Vec<u16> }
impl HuffTable {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if l as usize >= 16 { return Err("inflate: code len overflow".into()); }
            if l > 0 { counts[l as usize] += 1; }
        }
        let (mut offs, mut next, mut sum, mut code) = ([0u16; 16], [0u16; 16], 0u16, 0u16);
        for b in 1..16 {
            offs[b] = sum; sum = sum.saturating_add(counts[b]);
            code = (code + counts[b - 1]) << 1; next[b] = code;
        }
        let (mut symbols, mut fast) = (vec![0u16; lengths.len()], [0u32; 512]);
        for (sym, &len) in lengths.iter().enumerate() {
            if len == 0 { continue; }
            let l = len as usize;
            symbols[offs[l] as usize] = sym as u16; offs[l] += 1;
            let c = next[l]; next[l] += 1;
            if l <= 9 {
                let mut rev = 0usize;
                for b in 0..l { if (c >> (l - 1 - b)) & 1 != 0 { rev |= 1 << b; } }
                let val = ((l as u32) << 16) | (sym as u32);
                let mut k = rev;
                while k < 512 { fast[k] = val; k += 1 << l; }
            }
        }
        Ok(Self { fast, counts, symbols })
    }
    #[inline(always)] fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, String> {
        br.fill();
        let e = self.fast[(br.buf as usize) & 511];
        if e != 0 {
            let l = (e >> 16) as u8;
            if br.cnt >= l { br.buf >>= l; br.cnt -= l; return Ok(e as u16); }
        }
        let (mut code, mut first, mut idx) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= br.read_bits(1)? as i32;
            let c = self.counts[len] as i32;
            if code - c < first {
                return self.symbols.get((idx + (code - first)) as usize).copied().ok_or_else(|| "inflate: bad sym".into());
            }
            idx += c; first = (first + c) << 1; code <<= 1;
        }
        Err("inflate: bad code".into())
    }
}
pub fn inflate_raw(src: &[u8]) -> Result<Vec<u8>, String> {
    const LB: [u16; 29] = [3,4,5,6,7,8,9,10,11,13,15,17,19,23,27,31,35,43,51,59,67,83,99,115,131,163,195,227,258];
    const LE: [u8; 29] = [0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3,4,4,4,4,5,5,5,5,0];
    const DB: [u16; 30] = [1,2,3,4,5,7,9,13,17,25,33,49,65,97,129,193,257,385,513,769,1025,1537,2049,3073,4097,6145,8193,12289,16385,24577];
    const DE: [u8; 30] = [0,0,0,0,1,1,2,2,3,3,4,4,5,5,6,6,7,7,8,8,9,9,10,10,11,11,12,12,13,13];
    const CL: [usize; 19] = [16,17,18,0,8,7,9,6,10,5,11,4,12,3,13,2,14,1,15];
    let (mut br, mut out) = (BitReader::new(src), Vec::with_capacity(src.len().saturating_mul(3)));
    loop {
        let (bfinal, btype) = (br.read_bits(1)?, br.read_bits(2)?);
        if btype == 0 {
            let drop = br.cnt & 7; br.buf >>= drop; br.cnt -= drop;
            let (len, nlen) = (br.read_bits(16)? as usize, br.read_bits(16)? as u16);
            if (len as u16) ^ 0xffff != nlen { return Err("inflate: stored len".into()); }
            for _ in 0..len { out.push(br.read_bits(8)? as u8); }
        } else if btype == 1 || btype == 2 {
            let (lt, dt) = if btype == 1 {
                let mut ll = [0u8; 288];
                ll[..144].fill(8); ll[144..256].fill(9); ll[256..280].fill(7); ll[280..288].fill(8);
                (HuffTable::from_lengths(&ll)?, HuffTable::from_lengths(&[5u8; 32])?)
            } else {
                let (hlit, hdist, hclen) = (br.read_bits(5)? as usize + 257, br.read_bits(5)? as usize + 1, br.read_bits(4)? as usize + 4);
                let mut cl = [0u8; 19];
                for i in 0..hclen { cl[CL[i]] = br.read_bits(3)? as u8; }
                let ct = HuffTable::from_lengths(&cl)?;
                let mut lens = Vec::with_capacity(hlit + hdist);
                while lens.len() < hlit + hdist {
                    match ct.decode(&mut br)? as usize {
                        s @ 0..=15 => lens.push(s as u8),
                        16 => { let p = *lens.last().ok_or("inflate: rep")?; let r = br.read_bits(2)? as usize + 3; lens.resize(lens.len() + r, p); }
                        17 => { let r = br.read_bits(3)? as usize + 3; lens.resize(lens.len() + r, 0); }
                        18 => { let r = br.read_bits(7)? as usize + 11; lens.resize(lens.len() + r, 0); }
                        _ => return Err("inflate: cl sym".into()),
                    }
                }
                if lens.len() != hlit + hdist { return Err("inflate: cl count".into()); }
                (HuffTable::from_lengths(&lens[..hlit])?, HuffTable::from_lengths(&lens[hlit..])?)
            };
            loop {
                let sym = lt.decode(&mut br)? as usize;
                if sym < 256 { out.push(sym as u8); }
                else if sym == 256 { break; }
                else {
                    let li = sym - 257;
                    if li >= LB.len() { return Err("inflate: len sym".into()); }
                    let len = LB[li] as usize + br.read_bits(LE[li])? as usize;
                    let di = dt.decode(&mut br)? as usize;
                    if di >= DB.len() { return Err("inflate: dist sym".into()); }
                    let dist = DB[di] as usize + br.read_bits(DE[di])? as usize;
                    if dist == 0 || dist > out.len() { return Err("inflate: dist range".into()); }
                    if dist >= len { let s = out.len() - dist; out.extend_from_within(s..s + len); }
                    else { for _ in 0..len { out.push(out[out.len() - dist]); } }
                }
            }
        } else { return Err("inflate: btype 3".into()); }
        if bfinal != 0 { break; }
    }
    Ok(out)
}
fn read_apk_entries(f: &mut File) -> Result<(Vec<u8>, usize, u64), String> {
    let flen = f.metadata().map_err(|e| e.to_string())?.len();
    let tlen = flen.min(65558) as usize;
    if tlen < 22 { return Err("ZIP too short".into()); }
    f.seek(SeekFrom::Start(flen - tlen as u64)).map_err(|e| e.to_string())?;
    let mut tail = vec![0u8; tlen];
    f.read_exact(&mut tail).map_err(|e| e.to_string())?;
    let eocd = (0..=tlen - 22).rev().find(|&p| tail.get(p..p + 4) == Some(&[0x50, 0x4b, 0x05, 0x06])).ok_or("ZIP EOCD not found")?;
    let (total, cd_sz, cd_off) = (u16_le(&tail, eocd + 10)? as usize, u32_le(&tail, eocd + 12)? as u64, u32_le(&tail, eocd + 16)? as u64);
    if cd_off.checked_add(cd_sz).is_none_or(|e| e > flen) { return Err("ZIP CD OOB".into()); }
    f.seek(SeekFrom::Start(cd_off)).map_err(|e| e.to_string())?;
    let mut cd = vec![0u8; cd_sz as usize];
    f.read_exact(&mut cd).map_err(|e| e.to_string())?;
    let (mut pos, mut dex_cnt, mut dex_bytes, mut mloc) = (0usize, 0usize, 0u64, None);
    for _ in 0..total {
        if u32_le(&cd, pos)? != 0x02014b50 { return Err("ZIP CD sig".into()); }
        let (method, comp_sz, uncomp_sz) = (u16_le(&cd, pos + 10)?, u32_le(&cd, pos + 20)? as usize, u32_le(&cd, pos + 24)? as u64);
        let (nlen, elen, clen, loff) = (u16_le(&cd, pos + 28)? as usize, u16_le(&cd, pos + 30)? as usize, u16_le(&cd, pos + 32)? as usize, u32_le(&cd, pos + 42)? as u64);
        let nend = pos + 46 + nlen;
        let next = nend.checked_add(elen).and_then(|v| v.checked_add(clen)).filter(|&v| v <= cd.len()).ok_or("ZIP CD entry OOB")?;
        let name = std::str::from_utf8(cd.get(pos + 46..nend).ok_or("ZIP name OOB")?).unwrap_or("");
        if name.starts_with("classes") && name.ends_with(".dex") && !name.contains('/') { dex_cnt += 1; dex_bytes = dex_bytes.saturating_add(uncomp_sz); }
        else if name == "AndroidManifest.xml" { mloc = Some((method, comp_sz, loff)); }
        pos = next;
    }
    let (method, comp_sz, loff) = mloc.ok_or("AndroidManifest.xml not found")?;
    if loff.checked_add(30).is_none_or(|e| e > flen) { return Err("ZIP local OOB".into()); }
    f.seek(SeekFrom::Start(loff)).map_err(|e| e.to_string())?;
    let mut lh = [0u8; 30];
    f.read_exact(&mut lh).map_err(|e| e.to_string())?;
    if u32_le(&lh, 0)? != 0x04034b50 { return Err("ZIP local sig".into()); }
    let doff = loff + 30 + u16_le(&lh, 26)? as u64 + u16_le(&lh, 28)? as u64;
    if doff.checked_add(comp_sz as u64).is_none_or(|e| e > flen) { return Err("ZIP data OOB".into()); }
    f.seek(SeekFrom::Start(doff)).map_err(|e| e.to_string())?;
    let mut comp = vec![0u8; comp_sz];
    f.read_exact(&mut comp).map_err(|e| e.to_string())?;
    let manifest = match method { 0 => comp, 8 => inflate_raw(&comp)?, _ => return Err(format!("ZIP method {method}")) };
    Ok((manifest, dex_cnt, dex_bytes))
}
pub fn parse_axml(data: &[u8]) -> Result<(String, u32, String, Vec<ComponentEntry>), String> {
    if data.len() < 8 { return Err("AXML too short".into()); }
    let (mut pos, mut strings, mut pkg, mut vc, mut vn, mut comps) = (8usize, Vec::<String>::new(), String::new(), 0u32, String::new(), Vec::new());
    fn str_at(s: &[String], idx: i32) -> Option<&str> { usize::try_from(idx).ok().and_then(|i| s.get(i)).map(String::as_str) }
    while pos + 8 <= data.len() {
        let (ctype, csize) = (u16_le(data, pos)?, u32_le(data, pos + 4)? as usize);
        let Some(cend) = pos.checked_add(csize).filter(|&e| csize >= 8 && e <= data.len()) else { break };
        if ctype == 0x0001 && csize >= 28 {
            let (scount, utf8, pstart) = (u32_le(data, pos + 8)? as usize, (u32_le(data, pos + 16)? & 256) != 0, pos.saturating_add(u32_le(data, pos + 20)? as usize));
            let count = scount.min((cend.saturating_sub(pos + 28)) / 4);
            strings.reserve(count);
            for i in 0..count {
                let mut p = pstart.saturating_add(u32_le(data, pos + 28 + i * 4)? as usize);
                if p >= cend { strings.push(String::new()); continue; }
                if utf8 {
                    p += if *data.get(p).unwrap_or(&0) & 0x80 != 0 { 2 } else { 1 };
                    let Some(&b1) = data.get(p) else { strings.push(String::new()); continue; };
                    p += 1;
                    let blen = if b1 & 0x80 != 0 { let lo = *data.get(p).unwrap_or(&0) as usize; p += 1; ((b1 as usize & 0x7f) << 8) | lo } else { b1 as usize };
                    strings.push(String::from_utf8_lossy(data.get(p..p.saturating_add(blen).min(cend)).unwrap_or(&[])).into_owned());
                } else {
                    let hi = u16_le(data, p).unwrap_or(0) as usize; p = p.saturating_add(2);
                    let u16len = if hi & 0x8000 != 0 { let lo = u16_le(data, p).unwrap_or(0) as usize; p = p.saturating_add(2); ((hi & 0x7fff) << 16) | lo } else { hi };
                    let units: Vec<u16> = data.get(p..p.saturating_add(u16len.saturating_mul(2)).min(cend)).unwrap_or(&[]).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    strings.push(String::from_utf16_lossy(&units));
                }
            }
        } else if ctype == 0x0102 && csize >= 36 {
            let (nidx, astart, asize, acnt) = (i32_le(data, pos + 20)?, u16_le(data, pos + 24)? as usize, u16_le(data, pos + 26)? as usize, u16_le(data, pos + 28)? as usize);
            let (tag, apos) = (str_at(&strings, nidx).unwrap_or(""), pos + 16 + astart);
            let (mut ap, mut avc, mut avn, mut aname, mut aproc) = (None, None, None, None, None);
            if asize >= 20 {
                for i in 0..acnt {
                    let Some(off) = i.checked_mul(asize).and_then(|d| apos.checked_add(d)).filter(|&o| o.checked_add(20).is_some_and(|e| e <= cend)) else { break };
                    let (k, ridx, atype, adata) = (str_at(&strings, i32_le(data, off + 4)?).unwrap_or(""), i32_le(data, off + 8)?, data[off + 15], i32_le(data, off + 16)?);
                    let sv = (atype == 3).then(|| str_at(&strings, adata)).flatten().or_else(|| str_at(&strings, ridx));
                    match (tag, k) {
                        ("manifest", "package") => ap = sv.map(str::to_string),
                        ("manifest", "versionCode") => avc = Some(adata as u32),
                        ("manifest", "versionName") => avn = sv.map(str::to_string),
                        ("service" | "receiver" | "provider" | "activity", "name") => aname = sv.map(str::to_string),
                        ("service" | "receiver" | "provider" | "activity", "process") => aproc = sv.map(str::to_string),
                        _ => {}
                    }
                }
            }
            if tag == "manifest" {
                if let Some(p) = ap { pkg = p; }
                if let Some(v) = avc { vc = v; }
                if let Some(v) = avn { vn = v; }
            } else if let Some(n) = aname.filter(|_| matches!(tag, "service" | "receiver" | "provider" | "activity")) {
                comps.push(ComponentEntry { kind: tag.into(), name: n, process: aproc.unwrap_or_else(|| "<main>".into()) });
            }
        }
        pos = cend;
    }
    Ok((pkg, vc, vn, comps))
}
pub fn inspect_apk(path: &Path) -> Result<ApkReport, String> {
    let mut f = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let (m, dex_count, dex_bytes) = read_apk_entries(&mut f)?;
    let (package, version_code, version_name, components) = parse_axml(&m)?;
    Ok(ApkReport { package, version_code, version_name, dex_count, dex_bytes, components })
}
