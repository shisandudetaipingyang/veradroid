// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure-Rust APK (ZIP + RFC 1951 inflate) and Android Binary XML (AXML) parser.

use std::fs::File;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ComponentEntry {
    pub kind: String,
    pub name: String,
    pub process: String,
}

#[derive(Debug, Clone)]
pub struct ApkReport {
    pub package: String,
    pub version_code: u32,
    pub version_name: String,
    pub dex_count: usize,
    pub dex_bytes: u64,
    pub components: Vec<ComponentEntry>,
}

fn u16_le(b: &[u8], off: usize) -> Result<u16, String> {
    b.get(off..off + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| "unexpected EOF (u16)".to_string())
}

fn u32_le(b: &[u8], off: usize) -> Result<u32, String> {
    b.get(off..off + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| "unexpected EOF (u32)".to_string())
}

fn i32_le(b: &[u8], off: usize) -> Result<i32, String> {
    b.get(off..off + 4)
        .map(|s| i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| "unexpected EOF (i32)".to_string())
}

// ---- Minimal RFC 1951 Inflate (Stored / Fixed / Dynamic Huffman) ----

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u32,
    bit_cnt: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, byte_pos: 0, bit_buf: 0, bit_cnt: 0 }
    }

    fn ensure(&mut self, n: u8) -> Result<(), String> {
        while self.bit_cnt < n {
            let b = *self.data.get(self.byte_pos).ok_or_else(|| "inflate: truncated stream".to_string())?;
            self.byte_pos += 1;
            self.bit_buf |= (b as u32) << self.bit_cnt;
            self.bit_cnt += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u8) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure(n)?;
        let val = self.bit_buf & ((1u32 << n) - 1);
        self.bit_buf >>= n;
        self.bit_cnt -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop = self.bit_cnt & 7;
        self.bit_buf >>= drop;
        self.bit_cnt -= drop;
    }

    fn read_aligned_u16(&mut self) -> Result<u16, String> {
        self.align_byte();
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }
}

struct HuffTable {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTable {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len as usize >= counts.len() {
                return Err("inflate: huffman code length overflow".to_string());
            }
            if len > 0 {
                counts[len as usize] += 1;
            }
        }
        let mut offs = [0u16; 16];
        let mut sum = 0u16;
        for bits in 1..16 {
            offs[bits] = sum;
            sum = sum.saturating_add(counts[bits]);
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = offs[len as usize] as usize;
                offs[len as usize] += 1;
                symbols[idx] = sym as u16;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, String> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for len in 1..16 {
            code |= br.read_bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                let sym_idx = (index + (code - first)) as usize;
                return self.symbols.get(sym_idx).copied().ok_or_else(|| "inflate: invalid symbol".to_string());
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("inflate: invalid huffman code".to_string())
    }
}

fn inflate_raw(src: &[u8]) -> Result<Vec<u8>, String> {
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
        35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
        3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
        257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
        7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
    ];
    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];

    let mut br = BitReader::new(src);
    let mut out = Vec::with_capacity(src.len() * 2);

    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;
        if btype == 0 {
            let len = br.read_aligned_u16()? as usize;
            let nlen = br.read_aligned_u16()?;
            if (len as u16) ^ 0xffff != nlen {
                return Err("inflate: stored block length mismatch".to_string());
            }
            for _ in 0..len {
                out.push(br.read_bits(8)? as u8);
            }
        } else if btype == 1 || btype == 2 {
            let (lit_tbl, dist_tbl) = if btype == 1 {
                let mut lit_len = [0u8; 288];
                lit_len[..144].fill(8);
                lit_len[144..256].fill(9);
                lit_len[256..280].fill(7);
                lit_len[280..288].fill(8);
                let dist_len = [5u8; 32];
                (HuffTable::from_lengths(&lit_len)?, HuffTable::from_lengths(&dist_len)?)
            } else {
                let hlit = br.read_bits(5)? as usize + 257;
                let hdist = br.read_bits(5)? as usize + 1;
                let hclen = br.read_bits(4)? as usize + 4;
                let mut cl_lens = [0u8; 19];
                for i in 0..hclen {
                    cl_lens[CL_ORDER[i]] = br.read_bits(3)? as u8;
                }
                let cl_tbl = HuffTable::from_lengths(&cl_lens)?;
                let total = hlit + hdist;
                let mut lens = Vec::with_capacity(total);
                while lens.len() < total {
                    let sym = cl_tbl.decode(&mut br)? as usize;
                    match sym {
                        0..=15 => lens.push(sym as u8),
                        16 => {
                            let prev = *lens.last().ok_or_else(|| "inflate: bad repeat".to_string())?;
                            let rep = br.read_bits(2)? as usize + 3;
                            for _ in 0..rep {
                                lens.push(prev);
                            }
                        }
                        17 => {
                            let rep = br.read_bits(3)? as usize + 3;
                            for _ in 0..rep {
                                lens.push(0);
                            }
                        }
                        18 => {
                            let rep = br.read_bits(7)? as usize + 11;
                            for _ in 0..rep {
                                lens.push(0);
                            }
                        }
                        _ => return Err("inflate: bad code length symbol".to_string()),
                    }
                }
                if lens.len() != total {
                    return Err("inflate: code length count mismatch".to_string());
                }
                (
                    HuffTable::from_lengths(&lens[..hlit])?,
                    HuffTable::from_lengths(&lens[hlit..])?,
                )
            };

            loop {
                let sym = lit_tbl.decode(&mut br)? as usize;
                if sym < 256 {
                    out.push(sym as u8);
                } else if sym == 256 {
                    break;
                } else {
                    let li = sym - 257;
                    if li >= LEN_BASE.len() {
                        return Err("inflate: invalid length symbol".to_string());
                    }
                    let length = LEN_BASE[li] as usize + br.read_bits(LEN_EXTRA[li])? as usize;
                    let di = dist_tbl.decode(&mut br)? as usize;
                    if di >= DIST_BASE.len() {
                        return Err("inflate: invalid distance symbol".to_string());
                    }
                    let dist = DIST_BASE[di] as usize + br.read_bits(DIST_EXTRA[di])? as usize;
                    if dist == 0 || dist > out.len() {
                        return Err("inflate: distance out of range".to_string());
                    }
                    for _ in 0..length {
                        let b = out[out.len() - dist];
                        out.push(b);
                    }
                }
            }
        } else {
            return Err("inflate: reserved block type".to_string());
        }

        if bfinal != 0 {
            break;
        }
    }
    Ok(out)
}

// ---- Minimal ZIP reader ----

fn read_apk_entries(apk: &[u8]) -> Result<(Vec<u8>, usize, u64), String> {
    // Locate End of Central Directory (0x06054b50) scanning from tail
    let min_pos = apk.len().saturating_sub(65558);
    let mut eocd = None;
    let mut p = apk.len().saturating_sub(22);
    loop {
        if apk.get(p..p + 4) == Some(&[0x50, 0x4b, 0x05, 0x06]) {
            eocd = Some(p);
            break;
        }
        if p <= min_pos {
            break;
        }
        p -= 1;
    }
    let eocd_off = eocd.ok_or_else(|| "ZIP EOCD not found".to_string())?;
    let total_entries = u16_le(apk, eocd_off + 10)? as usize;
    let cd_offset = u32_le(apk, eocd_off + 16)? as usize;

    let mut pos = cd_offset;
    let mut dex_count = 0usize;
    let mut dex_bytes = 0u64;
    let mut manifest_data: Option<Vec<u8>> = None;

    for _ in 0..total_entries {
        if u32_le(apk, pos)? != 0x02014b50 {
            return Err("ZIP central directory signature mismatch".to_string());
        }
        let method = u16_le(apk, pos + 10)?;
        let comp_size = u32_le(apk, pos + 20)? as usize;
        let uncomp_size = u32_le(apk, pos + 24)? as u64;
        let name_len = u16_le(apk, pos + 28)? as usize;
        let extra_len = u16_le(apk, pos + 30)? as usize;
        let comment_len = u16_le(apk, pos + 32)? as usize;
        let local_off = u32_le(apk, pos + 42)? as usize;
        let name = std::str::from_utf8(
            apk.get(pos + 46..pos + 46 + name_len)
                .ok_or_else(|| "ZIP name out of bounds".to_string())?,
        )
        .unwrap_or("");

        if name.starts_with("classes") && name.ends_with(".dex") && !name.contains('/') {
            dex_count += 1;
            dex_bytes += uncomp_size;
        } else if name == "AndroidManifest.xml" {
            if u32_le(apk, local_off)? != 0x04034b50 {
                return Err("ZIP local header signature mismatch".to_string());
            }
            let l_name_len = u16_le(apk, local_off + 26)? as usize;
            let l_extra_len = u16_le(apk, local_off + 28)? as usize;
            let data_start = local_off + 30 + l_name_len + l_extra_len;
            let comp_slice = apk
                .get(data_start..data_start + comp_size)
                .ok_or_else(|| "ZIP entry data out of bounds".to_string())?;
            manifest_data = Some(match method {
                0 => comp_slice.to_vec(),
                8 => inflate_raw(comp_slice)?,
                _ => return Err(format!("unsupported ZIP compression method: {method}")),
            });
        }

        pos += 46 + name_len + extra_len + comment_len;
    }

    let manifest = manifest_data.ok_or_else(|| "AndroidManifest.xml not found in APK".to_string())?;
    Ok((manifest, dex_count, dex_bytes))
}

// ---- Android Binary XML (AXML) parser ----

fn parse_axml(data: &[u8]) -> Result<(String, u32, String, Vec<ComponentEntry>), String> {
    if data.len() < 8 {
        return Err("AXML too short".to_string());
    }
    let mut pos = 8usize;
    let mut strings: Vec<String> = Vec::new();
    let mut package = String::new();
    let mut version_code = 0u32;
    let mut version_name = String::new();
    let mut components = Vec::new();

    while pos + 8 <= data.len() {
        let ctype = u16_le(data, pos)?;
        let hlen = u16_le(data, pos + 2)? as usize;
        let csize = u32_le(data, pos + 4)? as usize;
        if csize < 8 || pos + csize > data.len() {
            break;
        }

        if ctype == 0x0001 {
            // RES_STRING_POOL_TYPE
            let scount = u32_le(data, pos + 8)? as usize;
            let flags = u32_le(data, pos + 16)?;
            let soff = u32_le(data, pos + 20)? as usize;
            let is_utf8 = (flags & (1 << 8)) != 0;
            let pool_start = pos + soff;
            strings.reserve(scount);
            for i in 0..scount {
                let off = u32_le(data, pos + hlen + i * 4)? as usize;
                let mut p = pool_start + off;
                if p >= pos + csize {
                    strings.push(String::new());
                    continue;
                }
                if is_utf8 {
                    let b1 = data[p];
                    p += 1;
                    if (b1 & 0x80) != 0 {
                        p += 1;
                    }
                    let b2 = *data.get(p).unwrap_or(&0);
                    p += 1;
                    let u8len = if (b2 & 0x80) != 0 {
                        let b3 = *data.get(p).unwrap_or(&0);
                        p += 1;
                        (((b2 & 0x7f) as usize) << 8) | (b3 as usize)
                    } else {
                        b2 as usize
                    };
                    let end = (p + u8len).min(pos + csize);
                    strings.push(String::from_utf8_lossy(&data[p..end]).into_owned());
                } else {
                    let mut u16len = u16_le(data, p)? as usize;
                    p += 2;
                    if (u16len & 0x8000) != 0 {
                        let lo = u16_le(data, p)? as usize;
                        p += 2;
                        u16len = ((u16len & 0x7fff) << 16) | lo;
                    }
                    let end = (p + u16len * 2).min(pos + csize);
                    let units: Vec<u16> = data[p..end]
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    strings.push(String::from_utf16_lossy(&units));
                }
            }
        } else if ctype == 0x0102 {
            // RES_XML_START_ELEMENT_TYPE
            let name_idx = i32_le(data, pos + 20)?;
            let attr_start = u16_le(data, pos + 24)? as usize;
            let attr_size = u16_le(data, pos + 26)? as usize;
            let attr_count = u16_le(data, pos + 28)? as usize;
            let tag = if name_idx >= 0 && (name_idx as usize) < strings.len() {
                strings[name_idx as usize].as_str()
            } else {
                ""
            };
            let apos = pos + 16 + attr_start;

            let mut attr_pkg = None;
            let mut attr_vc = None;
            let mut attr_vn = None;
            let mut attr_name = None;
            let mut attr_proc = None;

            for i in 0..attr_count {
                let off = apos + i * attr_size;
                let aname_idx = i32_le(data, off + 4)?;
                let araw_idx = i32_le(data, off + 8)?;
                let atype = data[off + 15];
                let adata = i32_le(data, off + 16)?;
                let k = if aname_idx >= 0 && (aname_idx as usize) < strings.len() {
                    strings[aname_idx as usize].as_str()
                } else {
                    ""
                };
                let str_val = if atype == 0x03 && adata >= 0 && (adata as usize) < strings.len() {
                    Some(strings[adata as usize].as_str())
                } else if araw_idx >= 0 && (araw_idx as usize) < strings.len() {
                    Some(strings[araw_idx as usize].as_str())
                } else {
                    None
                };

                match (tag, k) {
                    ("manifest", "package") => attr_pkg = str_val.map(|s| s.to_string()),
                    ("manifest", "versionCode") => attr_vc = Some(adata as u32),
                    ("manifest", "versionName") => attr_vn = str_val.map(|s| s.to_string()),
                    ("service" | "receiver" | "provider" | "activity", "name") => {
                        attr_name = str_val.map(|s| s.to_string());
                    }
                    ("service" | "receiver" | "provider" | "activity", "process") => {
                        attr_proc = str_val.map(|s| s.to_string());
                    }
                    _ => {}
                }
            }

            if tag == "manifest" {
                if let Some(p) = attr_pkg {
                    package = p;
                }
                if let Some(vc) = attr_vc {
                    version_code = vc;
                }
                if let Some(vn) = attr_vn {
                    version_name = vn;
                }
            } else if matches!(tag, "service" | "receiver" | "provider" | "activity") {
                if let Some(n) = attr_name {
                    components.push(ComponentEntry {
                        kind: tag.to_string(),
                        name: n,
                        process: attr_proc.unwrap_or_else(|| "<main>".to_string()),
                    });
                }
            }
        }

        pos += csize;
    }

    Ok((package, version_code, version_name, components))
}

pub fn inspect_apk(path: &Path) -> Result<ApkReport, String> {
    let mut f = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| format!("read {}: {e}", path.display()))?;
    let (manifest_bytes, dex_count, dex_bytes) = read_apk_entries(&buf)?;
    let (package, version_code, version_name, components) = parse_axml(&manifest_bytes)?;
    Ok(ApkReport {
        package,
        version_code,
        version_name,
        dex_count,
        dex_bytes,
        components,
    })
}
