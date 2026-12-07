//! resources.arsc parser with a simple "default phone" configuration picker.

use std::collections::HashMap;

use super::binxml::{ResValue, TYPE_DIMENSION, TYPE_REFERENCE, TYPE_STRING, dimension_to_dp, parse_string_pool, rd16, rd32};

#[derive(Debug, Clone, Copy, Default)]
pub struct Config {
    pub density: u16,
    pub has_lang: bool,
    pub night: bool,
    pub other: bool,
}

#[derive(Debug, Clone)]
pub enum EntryValue {
    Simple(ResValue),
    Complex { parent: u32, map: Vec<(u32, ResValue)> },
}

#[derive(Debug, Default)]
pub struct ResTable {
    pub values: Vec<String>,
    entries: HashMap<u32, Vec<(Config, EntryValue)>>,
    names: HashMap<u32, (String, String)>,
    by_name: HashMap<String, u32>,
}

fn parse_config(d: &[u8], off: usize) -> Config {
    let size = rd32(d, off) as usize;
    let b = |i: usize| if i < size { d.get(off + i).copied().unwrap_or(0) } else { 0 };
    let density = if size > 15 { rd16(d, off + 14) } else { 0 };
    let ui_mode = b(29);
    let mut other = false;
    for i in [4, 5, 6, 7, 12, 13, 16, 17, 18, 20, 21, 22, 23, 28, 30, 31, 32, 33, 34, 35] {
        if b(i) != 0 {
            other = true;
        }
    }
    Config { density, has_lang: b(8) != 0, night: ui_mode & 0x30 == 0x20, other }
}

fn score(c: &Config) -> i32 {
    let mut s = 0;
    if !c.has_lang {
        s += 10_000;
    }
    if !c.night {
        s += 5_000;
    }
    if !c.other {
        s += 2_000;
    }
    s + match c.density {
        0 => 100,
        0xfffe | 0xffff => 50,
        d => (d as i32).min(640) / 4,
    }
}

impl ResTable {
    pub fn parse(d: &[u8]) -> Result<ResTable, String> {
        if rd16(d, 0) != 0x0002 {
            return Err("not a resource table".into());
        }
        let mut t = ResTable::default();
        let total = (rd32(d, 4) as usize).min(d.len());
        let mut off = rd16(d, 2) as usize;
        while off + 8 <= total {
            let ty = rd16(d, off);
            let size = rd32(d, off + 4) as usize;
            if size < 8 {
                break;
            }
            match ty {
                0x0001 => t.values = parse_string_pool(d, off),
                0x0200 => t.parse_package(d, off, size),
                _ => {}
            }
            off += size;
        }
        Ok(t)
    }

    fn parse_package(&mut self, d: &[u8], off: usize, size: usize) {
        let header = rd16(d, off + 2) as usize;
        let pkg_id = rd32(d, off + 8);
        let type_strings = parse_string_pool(d, off + rd32(d, off + 268) as usize);
        let key_strings = parse_string_pool(d, off + rd32(d, off + 276) as usize);
        let end = (off + size).min(d.len());
        let mut c = off + header;
        while c + 8 <= end {
            let ty = rd16(d, c);
            let csize = rd32(d, c + 4) as usize;
            if csize < 8 {
                break;
            }
            if ty == 0x0201 {
                self.parse_type(d, c, pkg_id, &type_strings, &key_strings);
            }
            c += csize;
        }
    }

    fn parse_type(&mut self, d: &[u8], off: usize, pkg_id: u32, type_strings: &[String], keys: &[String]) {
        let header = rd16(d, off + 2) as usize;
        let type_id = d.get(off + 8).copied().unwrap_or(0) as u32;
        let flags = d.get(off + 9).copied().unwrap_or(0);
        let count = rd32(d, off + 12) as usize;
        let entries_start = rd32(d, off + 16) as usize;
        let config = parse_config(d, off + 20);
        let type_name = type_strings.get(type_id as usize - 1).cloned().unwrap_or_default();
        let mut slots: Vec<(usize, usize)> = Vec::with_capacity(count);
        for i in 0..count {
            if flags & 0x01 != 0 {
                let p = off + header + i * 4;
                slots.push((rd16(d, p) as usize, rd16(d, p + 2) as usize * 4));
            } else if flags & 0x02 != 0 {
                let v = rd16(d, off + header + i * 2);
                if v != 0xffff {
                    slots.push((i, v as usize * 4));
                }
            } else {
                let v = rd32(d, off + header + i * 4);
                if v != u32::MAX {
                    slots.push((i, v as usize));
                }
            }
        }
        for (idx, eoff) in slots {
            let e = off + entries_start + eoff;
            let eflags = rd16(d, e + 2);
            let id = (pkg_id << 24) | (type_id << 16) | idx as u32;
            let (key, value) = if eflags & 0x08 != 0 {
                (rd16(d, e) as u32, EntryValue::Simple(ResValue { ty: (eflags >> 8) as u8, data: rd32(d, e + 4) }))
            } else if eflags & 0x01 != 0 {
                let parent = rd32(d, e + 8);
                let n = rd32(d, e + 12) as usize;
                let esize = rd16(d, e) as usize;
                let map = (0..n.min(4096))
                    .map(|j| {
                        let m = e + esize + j * 12;
                        (rd32(d, m), ResValue { ty: d.get(m + 7).copied().unwrap_or(0), data: rd32(d, m + 8) })
                    })
                    .collect();
                (rd32(d, e + 4), EntryValue::Complex { parent, map })
            } else {
                let esize = rd16(d, e) as usize;
                (rd32(d, e + 4), EntryValue::Simple(ResValue { ty: d.get(e + esize + 3).copied().unwrap_or(0), data: rd32(d, e + esize + 4) }))
            };
            let key_name = keys.get(key as usize).cloned().unwrap_or_default();
            self.by_name.entry(format!("{type_name}/{key_name}")).or_insert(id);
            self.names.entry(id).or_insert((type_name.clone(), key_name));
            self.entries.entry(id).or_default().push((config, value));
        }
    }

    pub fn name_of(&self, id: u32) -> Option<(&str, &str)> {
        self.names.get(&id).map(|(t, k)| (t.as_str(), k.as_str()))
    }

    pub fn id_of(&self, type_name: &str, key: &str) -> Option<u32> {
        self.by_name.get(&format!("{type_name}/{key}")).copied()
    }

    pub fn entry(&self, id: u32) -> Option<&EntryValue> {
        self.entries.get(&id)?.iter().max_by_key(|(c, _)| score(c)).map(|(_, v)| v)
    }

    /// Follows reference chains to a concrete simple value.
    pub fn resolve(&self, mut v: ResValue) -> ResValue {
        for _ in 0..16 {
            if v.ty != TYPE_REFERENCE {
                break;
            }
            match self.entry(v.data) {
                Some(EntryValue::Simple(next)) => v = *next,
                _ => break,
            }
        }
        v
    }

    pub fn simple(&self, id: u32) -> Option<ResValue> {
        match self.entry(id)? {
            EntryValue::Simple(v) => Some(self.resolve(*v)),
            EntryValue::Complex { .. } => None,
        }
    }

    pub fn string(&self, id: u32) -> Option<String> {
        let v = self.simple(id)?;
        if v.ty == TYPE_STRING { self.values.get(v.data as usize).cloned() } else { Some(format_value(v)) }
    }

    pub fn color(&self, id: u32) -> Option<u32> {
        let v = self.simple(id)?;
        if v.is_color() { Some(v.data) } else { None }
    }

    pub fn dimen_dp(&self, id: u32) -> Option<f32> {
        let v = self.simple(id)?;
        if v.ty == TYPE_DIMENSION { Some(dimension_to_dp(v.data)) } else { None }
    }

    pub fn string_array(&self, id: u32) -> Vec<String> {
        match self.entry(id) {
            Some(EntryValue::Complex { map, .. }) => map
                .iter()
                .map(|(_, v)| {
                    let v = self.resolve(*v);
                    if v.ty == TYPE_STRING { self.values.get(v.data as usize).cloned().unwrap_or_default() } else { format_value(v) }
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// File path for layout/drawable/mipmap resources, preferring bitmaps for images.
    pub fn file_path(&self, id: u32, prefer_bitmap: bool) -> Option<String> {
        let list = self.entries.get(&id)?;
        let mut best: Option<(i32, String)> = None;
        for (c, v) in list {
            let EntryValue::Simple(v) = v else { continue };
            let v = self.resolve(*v);
            if v.ty != TYPE_STRING {
                continue;
            }
            let Some(path) = self.values.get(v.data as usize) else { continue };
            let mut s = score(c);
            if prefer_bitmap && !path.ends_with(".xml") {
                s += 50_000;
            }
            if best.as_ref().is_none_or(|(b, _)| s > *b) {
                best = Some((s, path.clone()));
            }
        }
        best.map(|(_, p)| p)
    }
}

pub fn format_value(v: ResValue) -> String {
    use super::binxml::*;
    match v.ty {
        TYPE_INT_BOOLEAN => (v.data != 0).to_string(),
        TYPE_FLOAT => f32::from_bits(v.data).to_string(),
        TYPE_DIMENSION => format!("{}dp", dimension_to_dp(v.data)),
        t if (TYPE_FIRST_COLOR..=TYPE_LAST_COLOR).contains(&t) => format!("#{:08x}", v.data),
        TYPE_INT_HEX => format!("0x{:x}", v.data),
        _ => (v.data as i32).to_string(),
    }
}
