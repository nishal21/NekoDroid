//! Full DEX container parser: strings, types, protos, fields, methods, class
//! definitions with class data, code items, try/catch tables and static values.

use std::rc::Rc;

pub const ACC_STATIC: u32 = 0x0008;
pub const ACC_INTERFACE: u32 = 0x0200;
pub const ACC_ABSTRACT: u32 = 0x0400;
pub const ACC_NATIVE: u32 = 0x0100;

#[derive(Debug)]
pub struct Proto {
    pub shorty: Rc<str>,
    pub ret: Rc<str>,
    pub params: Vec<Rc<str>>,
    pub sig: Rc<str>,
}

#[derive(Debug)]
pub struct FieldId {
    pub class: Rc<str>,
    pub ty: Rc<str>,
    pub name: Rc<str>,
}

#[derive(Debug)]
pub struct MethodId {
    pub class: Rc<str>,
    pub proto: u32,
    pub name: Rc<str>,
    /// `name(params)ret`, the dispatch key.
    pub key: Rc<str>,
}

#[derive(Debug)]
pub struct Handler {
    pub ty: Option<Rc<str>>,
    pub addr: u32,
}

#[derive(Debug)]
pub struct TryBlock {
    pub start: u32,
    pub end: u32,
    pub handlers: Vec<Handler>,
}

#[derive(Debug)]
pub struct Code {
    pub regs: u16,
    pub ins: u16,
    pub insns: Vec<u16>,
    pub tries: Vec<TryBlock>,
}

#[derive(Debug)]
pub struct EncodedField {
    pub field_idx: u32,
    pub access: u32,
}

#[derive(Debug)]
pub struct EncodedMethod {
    pub method_idx: u32,
    pub access: u32,
    pub code: Option<Rc<Code>>,
}

#[derive(Debug, Clone)]
pub enum EncValue {
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Str(u32),
    Type(u32),
    Bool(bool),
    Null,
    Other,
}

#[derive(Debug)]
pub struct ClassDef {
    pub name: Rc<str>,
    pub access: u32,
    pub super_name: Option<Rc<str>>,
    pub interfaces: Vec<Rc<str>>,
    pub static_fields: Vec<EncodedField>,
    pub instance_fields: Vec<EncodedField>,
    pub direct_methods: Vec<EncodedMethod>,
    pub virtual_methods: Vec<EncodedMethod>,
    pub static_values: Vec<EncValue>,
    /// Concatenated `dalvik.annotation.Signature`, when the class has one.
    pub signature: Option<Rc<str>>,
}

#[derive(Debug)]
pub struct Dex {
    pub strings: Vec<Rc<str>>,
    pub types: Vec<Rc<str>>,
    pub protos: Vec<Proto>,
    pub fields: Vec<FieldId>,
    pub methods: Vec<MethodId>,
    pub classes: Vec<ClassDef>,
}

struct Rd<'a> {
    d: &'a [u8],
}

impl Rd<'_> {
    fn u16(&self, off: usize) -> Result<u16, String> {
        self.d
            .get(off..off + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .ok_or_else(|| format!("u16 out of range at {off:#x}"))
    }
    fn u32(&self, off: usize) -> Result<u32, String> {
        self.d
            .get(off..off + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| format!("u32 out of range at {off:#x}"))
    }
    fn byte(&self, off: usize) -> Result<u8, String> {
        self.d.get(off).copied().ok_or_else(|| format!("byte out of range at {off:#x}"))
    }
    fn uleb(&self, off: &mut usize) -> Result<u32, String> {
        let mut result = 0u32;
        for i in 0..5 {
            let b = self.byte(*off)?;
            *off += 1;
            result |= ((b & 0x7f) as u32) << (7 * i);
            if b & 0x80 == 0 {
                break;
            }
        }
        Ok(result)
    }
    fn sleb(&self, off: &mut usize) -> Result<i32, String> {
        let mut result = 0i32;
        let mut shift = 0;
        loop {
            let b = self.byte(*off)?;
            *off += 1;
            result |= ((b & 0x7f) as i32) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                if shift < 32 && b & 0x40 != 0 {
                    result |= -1 << shift;
                }
                break;
            }
            if shift >= 35 {
                break;
            }
        }
        Ok(result)
    }
}

pub fn decode_mutf8(bytes: &[u8]) -> String {
    let mut units: Vec<u16> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let a = bytes[i] as u16;
        if a < 0x80 {
            units.push(a);
            i += 1;
        } else if a & 0xe0 == 0xc0 && i + 1 < bytes.len() {
            units.push(((a & 0x1f) << 6) | (bytes[i + 1] as u16 & 0x3f));
            i += 2;
        } else if a & 0xf0 == 0xe0 && i + 2 < bytes.len() {
            units.push(((a & 0x0f) << 12) | ((bytes[i + 1] as u16 & 0x3f) << 6) | (bytes[i + 2] as u16 & 0x3f));
            i += 3;
        } else {
            units.push(0xfffd);
            i += 1;
        }
    }
    String::from_utf16_lossy(&units)
}

impl Dex {
    pub fn parse(d: &[u8]) -> Result<Dex, String> {
        if d.len() < 0x70 || &d[0..4] != b"dex\n" {
            return Err("bad DEX magic".into());
        }
        let r = Rd { d };
        let string_ids_size = r.u32(0x38)? as usize;
        let string_ids_off = r.u32(0x3c)? as usize;
        let type_ids_size = r.u32(0x40)? as usize;
        let type_ids_off = r.u32(0x44)? as usize;
        let proto_ids_size = r.u32(0x48)? as usize;
        let proto_ids_off = r.u32(0x4c)? as usize;
        let field_ids_size = r.u32(0x50)? as usize;
        let field_ids_off = r.u32(0x54)? as usize;
        let method_ids_size = r.u32(0x58)? as usize;
        let method_ids_off = r.u32(0x5c)? as usize;
        let class_defs_size = r.u32(0x60)? as usize;
        let class_defs_off = r.u32(0x64)? as usize;

        let mut strings = Vec::with_capacity(string_ids_size);
        for i in 0..string_ids_size {
            let mut off = r.u32(string_ids_off + i * 4)? as usize;
            let _utf16_len = r.uleb(&mut off)?;
            let end = d[off..].iter().position(|&b| b == 0).map(|p| off + p).unwrap_or(d.len());
            strings.push(Rc::from(decode_mutf8(&d[off..end])));
        }
        let string = |idx: u32| -> Result<Rc<str>, String> {
            strings.get(idx as usize).cloned().ok_or_else(|| format!("string idx {idx} out of range"))
        };

        let mut types = Vec::with_capacity(type_ids_size);
        for i in 0..type_ids_size {
            types.push(string(r.u32(type_ids_off + i * 4)?)?);
        }
        let ty = |idx: u32| -> Result<Rc<str>, String> {
            types.get(idx as usize).cloned().ok_or_else(|| format!("type idx {idx} out of range"))
        };

        let mut protos = Vec::with_capacity(proto_ids_size);
        for i in 0..proto_ids_size {
            let base = proto_ids_off + i * 12;
            let shorty = string(r.u32(base)?)?;
            let ret = ty(r.u32(base + 4)?)?;
            let params_off = r.u32(base + 8)? as usize;
            let mut params = Vec::new();
            if params_off != 0 {
                let n = r.u32(params_off)? as usize;
                for j in 0..n {
                    params.push(ty(r.u16(params_off + 4 + j * 2)? as u32)?);
                }
            }
            let mut sig = String::from("(");
            for p in &params {
                sig.push_str(p);
            }
            sig.push(')');
            sig.push_str(&ret);
            protos.push(Proto { shorty, ret, params, sig: Rc::from(sig) });
        }

        let mut fields = Vec::with_capacity(field_ids_size);
        for i in 0..field_ids_size {
            let base = field_ids_off + i * 8;
            fields.push(FieldId {
                class: ty(r.u16(base)? as u32)?,
                ty: ty(r.u16(base + 2)? as u32)?,
                name: string(r.u32(base + 4)?)?,
            });
        }

        let mut methods = Vec::with_capacity(method_ids_size);
        for i in 0..method_ids_size {
            let base = method_ids_off + i * 8;
            let proto = r.u16(base + 2)? as u32;
            let name = string(r.u32(base + 4)?)?;
            let sig = &protos.get(proto as usize).ok_or("proto idx out of range")?.sig;
            let key: Rc<str> = Rc::from(format!("{name}{sig}"));
            methods.push(MethodId { class: ty(r.u16(base)? as u32)?, proto, name, key });
        }

        let mut classes = Vec::with_capacity(class_defs_size);
        for i in 0..class_defs_size {
            let base = class_defs_off + i * 32;
            let name = ty(r.u32(base)?)?;
            let access = r.u32(base + 4)?;
            let super_idx = r.u32(base + 8)?;
            let super_name = if super_idx == u32::MAX { None } else { Some(ty(super_idx)?) };
            let interfaces_off = r.u32(base + 12)? as usize;
            let mut interfaces = Vec::new();
            if interfaces_off != 0 {
                let n = r.u32(interfaces_off)? as usize;
                for j in 0..n {
                    interfaces.push(ty(r.u16(interfaces_off + 4 + j * 2)? as u32)?);
                }
            }
            let annotations_off = r.u32(base + 20)? as usize;
            let class_data_off = r.u32(base + 24)? as usize;
            let static_values_off = r.u32(base + 28)? as usize;
            let signature = read_class_signature(&r, annotations_off, &strings, &types);
            let mut def = ClassDef {
                name,
                access,
                super_name,
                interfaces,
                static_fields: Vec::new(),
                instance_fields: Vec::new(),
                direct_methods: Vec::new(),
                virtual_methods: Vec::new(),
                static_values: Vec::new(),
                signature,
            };
            if class_data_off != 0 {
                let mut off = class_data_off;
                let sf = r.uleb(&mut off)?;
                let inf = r.uleb(&mut off)?;
                let dm = r.uleb(&mut off)?;
                let vm = r.uleb(&mut off)?;
                for (count, out) in [(sf, &mut def.static_fields), (inf, &mut def.instance_fields)] {
                    let mut idx = 0u32;
                    for _ in 0..count {
                        idx += r.uleb(&mut off)?;
                        let access = r.uleb(&mut off)?;
                        out.push(EncodedField { field_idx: idx, access });
                    }
                }
                for (count, which) in [(dm, 0), (vm, 1)] {
                    let mut idx = 0u32;
                    for _ in 0..count {
                        idx += r.uleb(&mut off)?;
                        let access = r.uleb(&mut off)?;
                        let code_off = r.uleb(&mut off)? as usize;
                        let code = if code_off != 0 { Some(Rc::new(parse_code(&r, code_off, &types)?)) } else { None };
                        let m = EncodedMethod { method_idx: idx, access, code };
                        if which == 0 {
                            def.direct_methods.push(m);
                        } else {
                            def.virtual_methods.push(m);
                        }
                    }
                }
            }
            if static_values_off != 0 {
                let mut off = static_values_off;
                let n = r.uleb(&mut off)?;
                for _ in 0..n {
                    def.static_values.push(parse_value(&r, &mut off)?);
                }
            }
            classes.push(def);
        }

        Ok(Dex { strings, types, protos, fields, methods, classes })
    }
}

fn parse_code(r: &Rd, off: usize, types: &[Rc<str>]) -> Result<Code, String> {
    let regs = r.u16(off)?;
    let ins = r.u16(off + 2)?;
    let tries_size = r.u16(off + 6)? as usize;
    let insns_size = r.u32(off + 12)? as usize;
    let mut insns = Vec::with_capacity(insns_size);
    for i in 0..insns_size {
        insns.push(r.u16(off + 16 + i * 2)?);
    }
    let mut tries = Vec::with_capacity(tries_size);
    if tries_size > 0 {
        let mut toff = off + 16 + insns_size * 2;
        if insns_size % 2 == 1 {
            toff += 2;
        }
        let handlers_base = toff + tries_size * 8;
        for i in 0..tries_size {
            let t = toff + i * 8;
            let start = r.u32(t)?;
            let count = r.u16(t + 4)? as u32;
            let handler_off = r.u16(t + 6)? as usize;
            let mut hoff = handlers_base + handler_off;
            let size = r.sleb(&mut hoff)?;
            let mut handlers = Vec::new();
            for _ in 0..size.unsigned_abs() {
                let type_idx = r.uleb(&mut hoff)?;
                let addr = r.uleb(&mut hoff)?;
                handlers.push(Handler { ty: types.get(type_idx as usize).cloned(), addr });
            }
            if size <= 0 {
                let addr = r.uleb(&mut hoff)?;
                handlers.push(Handler { ty: None, addr });
            }
            tries.push(TryBlock { start, end: start + count, handlers });
        }
    }
    Ok(Code { regs, ins, insns, tries })
}

fn read_sized(r: &Rd, off: &mut usize, size: usize, sign_extend: bool) -> Result<u64, String> {
    let mut v = 0u64;
    for i in 0..size {
        v |= (r.byte(*off)? as u64) << (8 * i);
        *off += 1;
    }
    if sign_extend && size < 8 && v & (1 << (size * 8 - 1)) != 0 {
        v |= u64::MAX << (size * 8);
    }
    Ok(v)
}

fn parse_value(r: &Rd, off: &mut usize) -> Result<EncValue, String> {
    let head = r.byte(*off)?;
    *off += 1;
    let ty = head & 0x1f;
    let arg = (head >> 5) as usize;
    let size = arg + 1;
    Ok(match ty {
        0x00 => EncValue::Int(read_sized(r, off, size, true)? as i8 as i32),
        0x02 => EncValue::Int(read_sized(r, off, size, true)? as i16 as i32),
        0x03 => EncValue::Int(read_sized(r, off, size, false)? as u16 as i32),
        0x04 => EncValue::Int(read_sized(r, off, size, true)? as i32),
        0x06 => EncValue::Long(read_sized(r, off, size, true)? as i64),
        0x10 => {
            let v = read_sized(r, off, size, false)? << ((4 - size) * 8);
            EncValue::Float(f32::from_bits(v as u32))
        }
        0x11 => {
            let v = read_sized(r, off, size, false)? << ((8 - size) * 8);
            EncValue::Double(f64::from_bits(v))
        }
        0x17 => EncValue::Str(read_sized(r, off, size, false)? as u32),
        0x18 => EncValue::Type(read_sized(r, off, size, false)? as u32),
        0x15 | 0x16 | 0x19 | 0x1a | 0x1b => {
            read_sized(r, off, size, false)?;
            EncValue::Other
        }
        0x1c => {
            let n = r.uleb(off)?;
            for _ in 0..n {
                parse_value(r, off)?;
            }
            EncValue::Other
        }
        0x1d => {
            r.uleb(off)?;
            let n = r.uleb(off)?;
            for _ in 0..n {
                r.uleb(off)?;
                parse_value(r, off)?;
            }
            EncValue::Other
        }
        0x1e => EncValue::Null,
        0x1f => EncValue::Bool(arg != 0),
        _ => return Err(format!("bad encoded value type {ty:#x}")),
    })
}

/// A JVM generic type from a class signature. `Raw` is a descriptor (`Ljava/lang/String;`).
#[derive(Debug, Clone, PartialEq)]
pub enum GenType {
    Raw(String),
    Param { raw: String, args: Vec<GenType> },
    Array(Box<GenType>),
    Var(String),
}

struct SigP<'a> {
    s: &'a [u8],
    i: usize,
}

impl SigP<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn bump(&mut self) -> Option<u8> {
        let c = self.peek()?;
        self.i += 1;
        Some(c)
    }
}

fn parse_field(p: &mut SigP) -> Option<GenType> {
    match p.peek()? {
        b'L' => parse_class(p),
        b'[' => {
            p.bump();
            let c = p.peek()?;
            if matches!(c, b'L' | b'[' | b'T') {
                Some(GenType::Array(Box::new(parse_field(p)?)))
            } else {
                p.bump();
                Some(GenType::Raw(format!("[{}", c as char)))
            }
        }
        b'T' => {
            p.bump();
            let start = p.i;
            while p.peek().is_some_and(|c| c != b';') {
                p.bump();
            }
            let name = String::from_utf8_lossy(&p.s[start..p.i]).into_owned();
            p.bump();
            Some(GenType::Var(name))
        }
        _ => None,
    }
}

fn parse_arg(p: &mut SigP) -> Option<GenType> {
    match p.peek()? {
        b'*' => {
            p.bump();
            Some(GenType::Raw("Ljava/lang/Object;".into()))
        }
        b'+' | b'-' => {
            p.bump();
            parse_field(p)
        }
        _ => parse_field(p),
    }
}

fn parse_class(p: &mut SigP) -> Option<GenType> {
    if p.bump() != Some(b'L') {
        return None;
    }
    let mut raw = String::from("L");
    let mut args = Vec::new();
    loop {
        match p.peek()? {
            b'<' => {
                p.bump();
                args.clear();
                while p.peek()? != b'>' {
                    args.push(parse_arg(p)?);
                }
                p.bump();
            }
            b'.' => {
                p.bump();
                raw.push('$');
                args.clear();
            }
            b';' => {
                p.bump();
                raw.push(';');
                break;
            }
            c => {
                raw.push(c as char);
                p.bump();
            }
        }
    }
    if args.is_empty() { Some(GenType::Raw(raw)) } else { Some(GenType::Param { raw, args }) }
}

fn skip_formals(p: &mut SigP) -> Option<()> {
    if p.bump() != Some(b'<') {
        return None;
    }
    while p.peek()? != b'>' {
        while p.peek().is_some_and(|c| c != b':') {
            p.bump();
        }
        if p.peek() != Some(b':') {
            return None;
        }
        while p.peek() == Some(b':') {
            p.bump();
            if matches!(p.peek(), Some(b'L' | b'[' | b'T')) {
                parse_field(p)?;
            }
        }
    }
    p.bump();
    Some(())
}

/// Superclass portion of a class signature (`Lpkg/Super<LArg;>;` or with leading formals).
pub fn generic_superclass(sig: &str) -> Option<GenType> {
    let mut p = SigP { s: sig.as_bytes(), i: 0 };
    if p.peek() == Some(b'<') {
        skip_formals(&mut p)?;
    }
    parse_field(&mut p)
}

fn read_class_signature(r: &Rd, annotations_off: usize, strings: &[Rc<str>], types: &[Rc<str>]) -> Option<Rc<str>> {
    if annotations_off == 0 {
        return None;
    }
    let set_off = r.u32(annotations_off).ok()? as usize;
    if set_off == 0 {
        return None;
    }
    let count = r.u32(set_off).ok()? as usize;
    for i in 0..count {
        let ann = r.u32(set_off + 4 + i * 4).ok()? as usize;
        let mut off = ann + 1;
        let type_idx = r.uleb(&mut off).ok()?;
        let n_elem = r.uleb(&mut off).ok()?;
        let is_sig = types.get(type_idx as usize).is_some_and(|t| t.as_ref() == "Ldalvik/annotation/Signature;");
        if !is_sig {
            for _ in 0..n_elem {
                r.uleb(&mut off).ok()?;
                parse_value(r, &mut off).ok()?;
            }
            continue;
        }
        let mut text = String::new();
        for _ in 0..n_elem {
            r.uleb(&mut off).ok()?;
            if let Some(part) = sig_strings(r, &mut off, strings).ok().flatten() {
                text.push_str(&part);
            }
        }
        if !text.is_empty() {
            return Some(Rc::from(text));
        }
    }
    None
}

fn sig_strings(r: &Rd, off: &mut usize, strings: &[Rc<str>]) -> Result<Option<String>, String> {
    let head = r.byte(*off)?;
    *off += 1;
    let ty = head & 0x1f;
    let size = ((head >> 5) as usize) + 1;
    match ty {
        0x17 => {
            let idx = read_sized(r, off, size, false)? as usize;
            Ok(strings.get(idx).map(|s| s.to_string()))
        }
        0x1c => {
            let n = r.uleb(off)?;
            let mut acc = String::new();
            for _ in 0..n {
                if let Some(part) = sig_strings(r, off, strings)? {
                    acc.push_str(&part);
                }
            }
            Ok(Some(acc))
        }
        0x00 | 0x02 | 0x03 | 0x04 | 0x06 | 0x10 | 0x11 | 0x15 | 0x16 | 0x18 | 0x19 | 0x1a | 0x1b => {
            read_sized(r, off, size, false)?;
            Ok(None)
        }
        0x1d => {
            r.uleb(off)?;
            let n = r.uleb(off)?;
            for _ in 0..n {
                r.uleb(off)?;
                sig_strings(r, off, strings)?;
            }
            Ok(None)
        }
        0x1e | 0x1f => Ok(None),
        _ => Err(format!("bad encoded value type {ty:#x}")),
    }
}

#[cfg(test)]
mod sig_tests {
    use super::*;

    #[test]
    fn generic_superclass_reads_full_type() {
        let g = generic_superclass("Luy/kohesive/injekt/api/FullTypeReference<Leu/kanade/tachiyomi/ui/base/activity/BaseActivity;>;").unwrap();
        assert_eq!(
            g,
            GenType::Param {
                raw: "Luy/kohesive/injekt/api/FullTypeReference;".into(),
                args: vec![GenType::Raw("Leu/kanade/tachiyomi/ui/base/activity/BaseActivity;".into())],
            }
        );
    }

    #[test]
    fn generic_superclass_skips_formals() {
        let g = generic_superclass("<T:Ljava/lang/Object;>Ljava/util/ArrayList<TT;>;").unwrap();
        assert_eq!(
            g,
            GenType::Param { raw: "Ljava/util/ArrayList;".into(), args: vec![GenType::Var("T".into())] }
        );
    }
}
