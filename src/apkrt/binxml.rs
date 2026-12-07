//! Android binary XML (AXML) and shared ResChunk helpers (string pools, Res_value).

pub const TYPE_NULL: u8 = 0x00;
pub const TYPE_REFERENCE: u8 = 0x01;
pub const TYPE_ATTRIBUTE: u8 = 0x02;
pub const TYPE_STRING: u8 = 0x03;
pub const TYPE_FLOAT: u8 = 0x04;
pub const TYPE_DIMENSION: u8 = 0x05;
pub const TYPE_FRACTION: u8 = 0x06;
pub const TYPE_INT_DEC: u8 = 0x10;
pub const TYPE_INT_HEX: u8 = 0x11;
pub const TYPE_INT_BOOLEAN: u8 = 0x12;
pub const TYPE_FIRST_COLOR: u8 = 0x1c;
pub const TYPE_LAST_COLOR: u8 = 0x1f;

pub fn rd16(d: &[u8], off: usize) -> u16 {
    d.get(off..off + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0)
}

pub fn rd32(d: &[u8], off: usize) -> u32 {
    d.get(off..off + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0)
}

/// Parses a RES_STRING_POOL chunk starting at `off`.
pub fn parse_string_pool(d: &[u8], off: usize) -> Vec<String> {
    let header_size = rd16(d, off + 2) as usize;
    let count = rd32(d, off + 8) as usize;
    let flags = rd32(d, off + 16);
    let strings_start = rd32(d, off + 20) as usize;
    let utf8 = flags & 0x100 != 0;
    let mut out = Vec::with_capacity(count.min(1 << 20));
    for i in 0..count {
        let soff = rd32(d, off + header_size + i * 4) as usize;
        let mut p = off + strings_start + soff;
        if utf8 {
            let skip_len = |p: &mut usize| -> usize {
                let a = d.get(*p).copied().unwrap_or(0) as usize;
                *p += 1;
                if a & 0x80 != 0 {
                    let b = d.get(*p).copied().unwrap_or(0) as usize;
                    *p += 1;
                    ((a & 0x7f) << 8) | b
                } else {
                    a
                }
            };
            skip_len(&mut p);
            let len = skip_len(&mut p);
            let bytes = d.get(p..p + len).unwrap_or(&[]);
            out.push(String::from_utf8_lossy(bytes).into_owned());
        } else {
            let mut len = rd16(d, p) as usize;
            p += 2;
            if len & 0x8000 != 0 {
                len = ((len & 0x7fff) << 16) | rd16(d, p) as usize;
                p += 2;
            }
            let units: Vec<u16> = (0..len).map(|j| rd16(d, p + j * 2)).collect();
            out.push(String::from_utf16_lossy(&units));
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResValue {
    pub ty: u8,
    pub data: u32,
}

impl ResValue {
    pub fn is_color(&self) -> bool {
        (TYPE_FIRST_COLOR..=TYPE_LAST_COLOR).contains(&self.ty)
    }
}

pub fn complex_to_float(data: u32) -> f32 {
    const MULTS: [f32; 4] = [1.0 / 256.0, 1.0 / 32768.0, 1.0 / 8388608.0, 1.0 / 2147483648.0];
    let mantissa = (data & 0xffff_ff00) as i32 as f32;
    mantissa * MULTS[((data >> 4) & 3) as usize]
}

/// Converts a TYPE_DIMENSION complex value to density-independent pixels.
pub fn dimension_to_dp(data: u32) -> f32 {
    let v = complex_to_float(data);
    match data & 0xf {
        0 => v / 2.75,
        1 | 2 => v,
        3 => v * 160.0 / 72.0,
        4 => v * 160.0,
        5 => v * 160.0 / 25.4,
        _ => v,
    }
}

#[derive(Debug, Clone)]
pub struct XmlAttr {
    pub name: String,
    pub res_id: u32,
    pub raw: Option<String>,
    pub value: ResValue,
}

#[derive(Debug, Clone, Default)]
pub struct XmlElement {
    pub name: String,
    pub attrs: Vec<XmlAttr>,
    pub children: Vec<XmlElement>,
}

const ATTR_IDS: &[(u32, &str)] = &[
    (0x0101_0001, "label"),
    (0x0101_0002, "icon"),
    (0x0101_0003, "name"),
    (0x0101_000f, "exported"),
    (0x0101_0095, "textSize"),
    (0x0101_0097, "textStyle"),
    (0x0101_0098, "textColor"),
    (0x0101_00af, "gravity"),
    (0x0101_00b3, "layout_gravity"),
    (0x0101_00c4, "orientation"),
    (0x0101_00d0, "id"),
    (0x0101_00d4, "background"),
    (0x0101_00d5, "padding"),
    (0x0101_00d6, "paddingLeft"),
    (0x0101_00d7, "paddingTop"),
    (0x0101_00d8, "paddingRight"),
    (0x0101_00d9, "paddingBottom"),
    (0x0101_00dc, "visibility"),
    (0x0101_00f4, "layout_width"),
    (0x0101_00f5, "layout_height"),
    (0x0101_00f6, "layout_margin"),
    (0x0101_00f7, "layout_marginLeft"),
    (0x0101_00f8, "layout_marginTop"),
    (0x0101_00f9, "layout_marginRight"),
    (0x0101_00fa, "layout_marginBottom"),
    (0x0101_0106, "checked"),
    (0x0101_0119, "src"),
    (0x0101_014f, "text"),
    (0x0101_0150, "hint"),
    (0x0101_0181, "layout_weight"),
    (0x0101_021b, "versionCode"),
    (0x0101_021c, "versionName"),
    (0x0101_0220, "inputType"),
    (0x0101_026f, "onClick"),
];

impl XmlElement {
    pub fn attr(&self, name: &str) -> Option<&XmlAttr> {
        self.attrs.iter().find(|a| a.name == name)
    }

    pub fn attr_str(&self, name: &str) -> Option<&str> {
        self.attr(name).and_then(|a| a.raw.as_deref())
    }

    pub fn find_all<'a>(&'a self, name: &str, out: &mut Vec<&'a XmlElement>) {
        if self.name == name {
            out.push(self);
        }
        for c in &self.children {
            c.find_all(name, out);
        }
    }
}

pub fn parse_axml(d: &[u8]) -> Result<XmlElement, String> {
    if rd16(d, 0) != 0x0003 {
        return Err("not a binary XML document".into());
    }
    let total = (rd32(d, 4) as usize).min(d.len());
    let mut off = rd16(d, 2) as usize;
    let mut pool: Vec<String> = Vec::new();
    let mut res_ids: Vec<u32> = Vec::new();
    let mut stack: Vec<XmlElement> = Vec::new();
    let mut root: Option<XmlElement> = None;
    let s = |pool: &Vec<String>, idx: u32| -> Option<String> {
        if idx == u32::MAX { None } else { pool.get(idx as usize).cloned() }
    };

    while off + 8 <= total {
        let ty = rd16(d, off);
        let header = rd16(d, off + 2) as usize;
        let size = rd32(d, off + 4) as usize;
        if size < 8 {
            break;
        }
        match ty {
            0x0001 => pool = parse_string_pool(d, off),
            0x0180 => res_ids = (0..(size - header) / 4).map(|i| rd32(d, off + header + i * 4)).collect(),
            0x0102 => {
                let b = off + header;
                let name = s(&pool, rd32(d, b + 4)).unwrap_or_default();
                let attr_start = rd16(d, b + 8) as usize;
                let attr_size = rd16(d, b + 10) as usize;
                let attr_count = rd16(d, b + 12) as usize;
                let mut el = XmlElement { name, ..Default::default() };
                for i in 0..attr_count {
                    let a = b + attr_start + i * attr_size;
                    let name_idx = rd32(d, a + 4);
                    let res_id = res_ids.get(name_idx as usize).copied().unwrap_or(0);
                    let mut name = s(&pool, name_idx).unwrap_or_default();
                    if name.is_empty() {
                        if let Some((_, n)) = ATTR_IDS.iter().find(|(id, _)| *id == res_id) {
                            name = (*n).to_string();
                        }
                    }
                    let value = ResValue { ty: d.get(a + 15).copied().unwrap_or(0), data: rd32(d, a + 16) };
                    let mut raw = s(&pool, rd32(d, a + 8));
                    if raw.is_none() && value.ty == TYPE_STRING {
                        raw = s(&pool, value.data);
                    }
                    el.attrs.push(XmlAttr { name, res_id, raw, value });
                }
                stack.push(el);
            }
            0x0103 => {
                if let Some(el) = stack.pop() {
                    match stack.last_mut() {
                        Some(parent) => parent.children.push(el),
                        None => root = Some(el),
                    }
                }
            }
            _ => {}
        }
        off += size;
    }
    while let Some(el) = stack.pop() {
        match stack.last_mut() {
            Some(parent) => parent.children.push(el),
            None => root = Some(el),
        }
    }
    root.ok_or_else(|| "empty binary XML".into())
}
