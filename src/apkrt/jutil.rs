//! java.lang String/StringBuilder/boxing statics and java.util collections,
//! arrays, formatting and Random.

use std::rc::Rc;

use super::dexfile::{self, GenType};
use super::heap::Native;
use super::native::{
    BoxKind, box_f64, box_i64, box_kind, box_to_string, java_double, java_float, java_hash, new_box, opt_str, s, unbox, utf16,
};
use super::vm::{NativeCall, Vm, VmResult, pretty_class};

pub fn new_list(vm: &mut Vm, class: &str, items: Vec<u32>) -> u32 {
    let c = vm.heap.intern_class(class);
    vm.heap.alloc(c, Native::List(items))
}

pub fn new_map(vm: &mut Vm, class: &str, pairs: Vec<(u32, u32)>) -> u32 {
    let c = vm.heap.intern_class(class);
    vm.heap.alloc(c, Native::Map(pairs))
}

fn list_items(vm: &Vm, r: u32) -> Vec<u32> {
    match vm.heap.get(r).map(|o| &o.native) {
        Some(Native::List(v)) => v.clone(),
        Some(Native::Array(v)) => v.iter().map(|x| *x as u32).collect(),
        Some(Native::Map(m)) => m.iter().map(|(k, _)| *k).collect(),
        _ => Vec::new(),
    }
}

/// Items of any Iterable/Collection (native or app-defined).
pub fn collect_items(vm: &mut Vm, r: u32) -> VmResult<Vec<u32>> {
    if r == 0 {
        return Err(vm.npe("collection is null"));
    }
    if matches!(vm.heap.get(r).map(|o| &o.native), Some(Native::List(_) | Native::Array(_) | Native::Map(_))) {
        return Ok(list_items(vm, r));
    }
    let it = vm.call_virtual(r, "iterator()Ljava/util/Iterator;", &[])? as u32;
    let mut out = Vec::new();
    for _ in 0..100_000 {
        if vm.call_virtual(it, "hasNext()Z", &[])? == 0 {
            break;
        }
        out.push(vm.call_virtual(it, "next()Ljava/lang/Object;", &[])? as u32);
    }
    Ok(out)
}

pub fn fast_equals(vm: &mut Vm, a: u32, b: u32) -> VmResult<bool> {
    if a == b {
        return Ok(true);
    }
    if a == 0 || b == 0 {
        return Ok(false);
    }
    if let (Some(x), Some(y)) = (vm.heap.str(a), vm.heap.str(b)) {
        let both_str = matches!(vm.heap.get(a).map(|o| &o.native), Some(Native::Str(_))) && matches!(vm.heap.get(b).map(|o| &o.native), Some(Native::Str(_)));
        if both_str {
            return Ok(x == y);
        }
    }
    if let (Some((ka, va)), Some((kb, vb))) = (unbox(vm, a), unbox(vm, b)) {
        return Ok(ka == kb && va == vb);
    }
    vm.jequals(a, b)
}

pub fn compare(vm: &mut Vm, a: u32, b: u32, cmp: u32) -> VmResult<i32> {
    if cmp != 0 {
        return Ok(vm.call_virtual(cmp, "compare(Ljava/lang/Object;Ljava/lang/Object;)I", &[a, b])? as i32);
    }
    if let (Some(x), Some(y)) = (vm.heap.str(a), vm.heap.str(b)) {
        return Ok(utf16_cmp(&x, &y));
    }
    if let (Some((ka, va)), Some((kb, vb))) = (unbox(vm, a), unbox(vm, b)) {
        let (x, y) = (box_f64(ka, va), box_f64(kb, vb));
        return Ok(x.partial_cmp(&y).map(|o| o as i32).unwrap_or(0));
    }
    if a == 0 || b == 0 {
        return Err(vm.npe("compare with null"));
    }
    Ok(vm.call_virtual(a, "compareTo(Ljava/lang/Object;)I", &[b])? as i32)
}

fn utf16_cmp(a: &str, b: &str) -> i32 {
    let (x, y) = (utf16(a), utf16(b));
    for (p, q) in x.iter().zip(y.iter()) {
        if p != q {
            return *p as i32 - *q as i32;
        }
    }
    x.len() as i32 - y.len() as i32
}

pub fn sort_refs(vm: &mut Vm, items: &mut Vec<u32>, cmp: u32) -> VmResult<()> {
    if items.len() < 2 {
        return Ok(());
    }
    let mid = items.len() / 2;
    let mut left = items[..mid].to_vec();
    let mut right = items[mid..].to_vec();
    sort_refs(vm, &mut left, cmp)?;
    sort_refs(vm, &mut right, cmp)?;
    let (mut i, mut j) = (0, 0);
    items.clear();
    while i < left.len() && j < right.len() {
        if compare(vm, right[j], left[i], cmp)? < 0 {
            items.push(right[j]);
            j += 1;
        } else {
            items.push(left[i]);
            i += 1;
        }
    }
    items.extend_from_slice(&left[i..]);
    items.extend_from_slice(&right[j..]);
    Ok(())
}

pub fn parse_box(vm: &mut Vm, k: BoxKind, t: &str) -> VmResult<u64> {
    let bad = |vm: &mut Vm| vm.throw_new("Ljava/lang/NumberFormatException;", &format!("For input string: \"{t}\""));
    Ok(match k {
        BoxKind::Int | BoxKind::Short | BoxKind::Byte => t.parse::<i32>().map_err(|_| bad(vm))? as u32 as u64,
        BoxKind::Long => t.parse::<i64>().map_err(|_| bad(vm))? as u64,
        BoxKind::Float => (parse_float(t).ok_or_else(|| bad(vm))? as f32).to_bits() as u64,
        BoxKind::Double => parse_float(t).ok_or_else(|| bad(vm))?.to_bits(),
        BoxKind::Bool => t.eq_ignore_ascii_case("true") as u64,
        BoxKind::Char => t.chars().next().map(|c| c as u64).unwrap_or(0),
    })
}

fn parse_float(t: &str) -> Option<f64> {
    let t = t.trim();
    let t = t.strip_suffix(['f', 'F', 'd', 'D']).unwrap_or(t);
    match t {
        "NaN" => Some(f64::NAN),
        "Infinity" | "+Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        _ => t.parse::<f64>().ok(),
    }
}

/// Arguments of a `String.valueOf`/`append` style call rendered per declared type.
pub fn arg_to_string(vm: &mut Vm, c: &NativeCall, i: usize) -> VmResult<String> {
    let types = c.param_types();
    let t = types.get(i).copied().unwrap_or("Ljava/lang/Object;");
    Ok(match t {
        "I" | "S" | "B" => c.int(i).to_string(),
        "J" => c.long(i).to_string(),
        "F" => java_float(c.float(i)),
        "D" => java_double(c.double(i)),
        "Z" => (c.int(i) != 0).to_string(),
        "C" => char::from_u32(c.int(i) as u32 & 0xffff).map(String::from).unwrap_or_default(),
        "[C" => {
            let arr = vm.heap.array(c.obj(i)).cloned().unwrap_or_default();
            String::from_utf16_lossy(&arr.iter().map(|v| *v as u16).collect::<Vec<_>>())
        }
        _ => vm.str_of(c.obj(i))?,
    })
}

pub fn array_to_string(vm: &mut Vm, arr: u32) -> VmResult<String> {
    if arr == 0 {
        return Ok("null".into());
    }
    let class = vm.heap.class_of(arr).unwrap_or_else(|| Rc::from("[Ljava/lang/Object;"));
    let data = vm.heap.array(arr).cloned().unwrap_or_default();
    let mut parts = Vec::with_capacity(data.len());
    for v in data {
        parts.push(match &class[1..] {
            "I" | "S" | "B" => (v as u32 as i32).to_string(),
            "J" => (v as i64).to_string(),
            "F" => java_float(f32::from_bits(v as u32)),
            "D" => java_double(f64::from_bits(v)),
            "Z" => (v != 0).to_string(),
            "C" => char::from_u32(v as u32).map(String::from).unwrap_or_default(),
            _ => vm.str_of(v as u32)?,
        });
    }
    Ok(format!("[{}]", parts.join(", ")))
}

fn java_random_next(seed: &mut u64, bits: u32) -> i32 {
    *seed = (seed.wrapping_mul(0x5DEECE66D).wrapping_add(0xB)) & ((1u64 << 48) - 1);
    (*seed >> (48 - bits)) as i64 as i32
}

fn random_seed(s: i64) -> u64 {
    (s as u64 ^ 0x5DEECE66D) & ((1u64 << 48) - 1)
}

fn random_next_int(seed: &mut u64, bound: i32) -> i32 {
    if bound <= 0 {
        return java_random_next(seed, 32);
    }
    if bound & -bound == bound {
        return ((bound as i64 * java_random_next(seed, 31) as i64) >> 31) as i32;
    }
    loop {
        let bits = java_random_next(seed, 31);
        let val = bits % bound;
        if bits.wrapping_sub(val).wrapping_add(bound - 1) >= 0 {
            return val;
        }
    }
}

fn random_next_double(seed: &mut u64) -> f64 {
    let hi = java_random_next(seed, 26) as i64;
    let lo = java_random_next(seed, 27) as i64;
    ((hi << 27) + lo) as f64 * (1.0 / (1u64 << 53) as f64)
}

pub fn global_random(vm: &mut Vm) -> f64 {
    if vm.fw.rng_seed == 0 {
        vm.fw.rng_seed = random_seed(vm.fw.wall_ms as i64 ^ 0x2545F4914F6CDD1D);
    }
    random_next_double(&mut vm.fw.rng_seed)
}

/// Java `String.format` subset: %[idx$][flags][width][.prec](d|s|S|f|x|X|c|b|e|o|%|n).
pub fn java_format(vm: &mut Vm, fmt: &str, args: &[u32]) -> VmResult<String> {
    let mut out = String::new();
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    let mut next_arg = 0usize;
    while i < chars.len() {
        if chars[i] != '%' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        i += 1;
        let start = i;
        while i < chars.len() && !chars[i].is_ascii_alphabetic() && chars[i] != '%' {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let conv = chars[i];
        i += 1;
        let spec: String = chars[start..i - 1].iter().collect();
        if conv == '%' {
            out.push('%');
            continue;
        }
        if conv == 'n' {
            out.push('\n');
            continue;
        }
        let (idx, spec) = match spec.split_once('$') {
            Some((n, rest)) => (n.parse::<usize>().unwrap_or(1).saturating_sub(1), rest.to_string()),
            None => {
                let k = next_arg;
                next_arg += 1;
                (k, spec)
            }
        };
        let flags: String = spec.chars().take_while(|c| "-0+, #(".contains(*c)).collect();
        let rest = &spec[flags.len()..];
        let (width, prec) = match rest.split_once('.') {
            Some((w, p)) => (w.parse::<usize>().ok(), p.parse::<usize>().ok()),
            None => (rest.parse::<usize>().ok(), None),
        };
        let arg = args.get(idx).copied().unwrap_or(0);
        let boxed = unbox(vm, arg);
        let mut body = match conv.to_ascii_lowercase() {
            'd' => {
                let v = boxed.map(|(k, v)| box_i64(k, v)).unwrap_or(0);
                let mut t = v.abs().to_string();
                if flags.contains(',') {
                    t = group_digits(&t);
                }
                if v < 0 {
                    t.insert(0, '-');
                } else if flags.contains('+') {
                    t.insert(0, '+');
                }
                t
            }
            'f' => {
                let v = boxed.map(|(k, v)| box_f64(k, v)).unwrap_or(0.0);
                let p = prec.unwrap_or(6);
                let mut t = format!("{:.*}", p, round_half_up(v.abs(), p));
                if flags.contains(',') {
                    let (int, frac) = t.split_once('.').map(|(a, b)| (a.to_string(), format!(".{b}"))).unwrap_or((t.clone(), String::new()));
                    t = group_digits(&int) + &frac;
                }
                if v.is_sign_negative() && v != 0.0 {
                    t.insert(0, '-');
                } else if flags.contains('+') {
                    t.insert(0, '+');
                }
                t
            }
            'e' => {
                let v = boxed.map(|(k, v)| box_f64(k, v)).unwrap_or(0.0);
                let t = format!("{:.*e}", prec.unwrap_or(6), v);
                let (m, e) = t.split_once('e').unwrap_or((&t, "0"));
                let ev: i32 = e.parse().unwrap_or(0);
                format!("{m}e{}{:02}", if ev < 0 { '-' } else { '+' }, ev.abs())
            }
            'g' => {
                let v = boxed.map(|(k, v)| box_f64(k, v)).unwrap_or(0.0);
                format!("{:.*}", prec.unwrap_or(6), v)
            }
            'x' => match boxed {
                Some((BoxKind::Long, v)) => format!("{:x}", v),
                Some((k, v)) => format!("{:x}", box_i64(k, v) as i32 as u32),
                None => "0".into(),
            },
            'o' => match boxed {
                Some((k, v)) => format!("{:o}", box_i64(k, v) as i32 as u32),
                None => "0".into(),
            },
            'c' => match boxed {
                Some((k, v)) => char::from_u32(box_i64(k, v) as u32).map(String::from).unwrap_or_default(),
                None => String::new(),
            },
            'b' => match boxed {
                Some((BoxKind::Bool, v)) => (v != 0).to_string(),
                _ => (arg != 0).to_string(),
            },
            _ => vm.str_of(arg)?,
        };
        if let Some(p) = prec.filter(|_| conv.eq_ignore_ascii_case(&'s')) {
            body = body.chars().take(p).collect();
        }
        if conv.is_ascii_uppercase() {
            body = body.to_uppercase();
        }
        if let Some(w) = width {
            let len = body.chars().count();
            if len < w {
                let pad = w - len;
                if flags.contains('-') {
                    body.push_str(&" ".repeat(pad));
                } else if flags.contains('0') && !conv.eq_ignore_ascii_case(&'s') {
                    let neg = body.starts_with('-') || body.starts_with('+');
                    let at = if neg { 1 } else { 0 };
                    body.insert_str(at, &"0".repeat(pad));
                } else {
                    body.insert_str(0, &" ".repeat(pad));
                }
            }
        }
        out.push_str(&body);
    }
    Ok(out)
}

fn round_half_up(v: f64, places: usize) -> f64 {
    let m = 10f64.powi(places.min(15) as i32);
    let scaled = v * m;
    let r = (scaled + 1e-9 * scaled.abs().max(1.0)).round();
    if (r / m - v).abs() < 1.0 / m { r / m } else { v }
}

pub fn group_digits(int: &str) -> String {
    let b = int.as_bytes();
    let mut out = String::new();
    for (i, ch) in b.iter().enumerate() {
        if i > 0 && (b.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*ch as char);
    }
    out
}

fn split_java(s: &str, regex: &str, limit: i32) -> Vec<String> {
    let mut parts: Vec<String> = match regex {
        "\\s+" | " +" | "\\s" | "\\s*" => s.split(|c: char| c.is_whitespace()).filter(|p| regex != "\\s+" && regex != " +" || !p.is_empty()).map(String::from).collect(),
        "" => s.chars().map(String::from).collect(),
        _ => {
            let lit = if regex.len() == 2 && regex.starts_with('\\') {
                regex[1..].to_string()
            } else if regex.starts_with('[') && regex.ends_with(']') && regex.len() == 3 {
                regex[1..2].to_string()
            } else {
                regex.to_string()
            };
            if limit > 0 { s.splitn(limit as usize, lit.as_str()).map(String::from).collect() } else { s.split(lit.as_str()).map(String::from).collect() }
        }
    };
    if regex == "\\s+" && s.starts_with(char::is_whitespace) {
        parts.insert(0, String::new());
    }
    if limit == 0 {
        while parts.last().is_some_and(|p| p.is_empty()) && parts.len() > 1 {
            parts.pop();
        }
    }
    parts
}

fn str_array(vm: &mut Vm, items: &[String]) -> u32 {
    let refs: Vec<u64> = items.iter().map(|t| s(vm, t)).collect();
    vm.heap.new_array("[Ljava/lang/String;", refs)
}

fn sioobe(vm: &mut Vm, msg: String) -> super::vm::Flow {
    vm.throw_new("Ljava/lang/StringIndexOutOfBoundsException;", &msg)
}

fn string_call(vm: &mut Vm, c: &NativeCall, text: Rc<str>) -> VmResult<Option<u64>> {
    let k = &*c.key;
    let n = &*c.name;
    let arg_s = |vm: &mut Vm, i: usize| -> VmResult<String> { vm.str_of(c.obj(i)) };
    Ok(Some(match n {
        "length" => text.encode_utf16().count() as u64,
        "isEmpty" => text.is_empty() as u64,
        "isBlank" => text.trim().is_empty() as u64,
        "charAt" => {
            let i = c.int(0);
            let u = utf16(&text);
            match u.get(i as usize).filter(|_| i >= 0) {
                Some(ch) => *ch as u64,
                None => return Err(sioobe(vm, format!("index={i} length={}", u.len()))),
            }
        }
        "codePointAt" => utf16(&text).get(c.int(0) as usize).copied().unwrap_or(0) as u64,
        "equals" | "contentEquals" => {
            let o = c.obj(0);
            (vm.heap.str(o).is_some_and(|x| x == text)) as u64
        }
        "equalsIgnoreCase" => (opt_str(vm, c.obj(0)).is_some_and(|x| x.to_lowercase() == text.to_lowercase())) as u64,
        "hashCode" => java_hash(&text) as u32 as u64,
        "toString" | "intern" | "strip" if k.ends_with(")Ljava/lang/String;") && n != "strip" => c.this() as u64,
        "trim" | "strip" => s(vm, text.trim()),
        "stripLeading" => s(vm, text.trim_start()),
        "stripTrailing" => s(vm, text.trim_end()),
        "toUpperCase" => s(vm, &text.to_uppercase()),
        "toLowerCase" => s(vm, &text.to_lowercase()),
        "substring" | "subSequence" => {
            let u = utf16(&text);
            let b = c.int(0);
            let e = if c.param_count() > 1 { c.int(1) } else { u.len() as i32 };
            if b < 0 || e > u.len() as i32 || b > e {
                return Err(sioobe(vm, format!("begin {b}, end {e}, length {}", u.len())));
            }
            let t = String::from_utf16_lossy(&u[b as usize..e as usize]);
            s(vm, &t)
        }
        "indexOf" | "lastIndexOf" => {
            let u = utf16(&text);
            let needle: Vec<u16> = if c.param_char(0) == b'I' { vec![c.int(0) as u16] } else { utf16(&arg_s(vm, 0)?) };
            let from = if c.param_count() > 1 { Some(c.int(1)) } else { None };
            let r = if n == "indexOf" {
                let f = from.unwrap_or(0).max(0) as usize;
                (f..=u.len().saturating_sub(needle.len())).find(|&i| i + needle.len() <= u.len() && u[i..i + needle.len()] == needle[..])
            } else {
                let f = from.map(|x| x.max(-1)).unwrap_or(u.len() as i32);
                if f < 0 {
                    None
                } else {
                    (0..=(f as usize).min(u.len().saturating_sub(needle.len()))).rev().find(|&i| i + needle.len() <= u.len() && u[i..i + needle.len()] == needle[..])
                }
            };
            r.map(|x| x as i32).unwrap_or(-1) as u32 as u64
        }
        "contains" => {
            let t = arg_s(vm, 0)?;
            text.contains(t.as_str()) as u64
        }
        "startsWith" => {
            let t = arg_s(vm, 0)?;
            let off = if c.param_count() > 1 { c.int(1) as usize } else { 0 };
            let u = utf16(&text);
            let tu = utf16(&t);
            (off + tu.len() <= u.len() && u[off..off + tu.len()] == tu[..]) as u64
        }
        "endsWith" => {
            let t = arg_s(vm, 0)?;
            text.ends_with(t.as_str()) as u64
        }
        "concat" => {
            let t = arg_s(vm, 0)?;
            s(vm, &format!("{text}{t}"))
        }
        "replace" => {
            if c.param_char(0) == b'C' {
                let (a, b) = (char::from_u32(c.int(0) as u32).unwrap_or('\0'), char::from_u32(c.int(1) as u32).unwrap_or('\0'));
                s(vm, &text.replace(a, &b.to_string()))
            } else {
                let (a, b) = (arg_s(vm, 0)?, arg_s(vm, 1)?);
                s(vm, &text.replace(a.as_str(), &b))
            }
        }
        "replaceAll" | "replaceFirst" => {
            let (a, b) = (arg_s(vm, 0)?, arg_s(vm, 1)?);
            let lit = if a.len() == 2 && a.starts_with('\\') { a[1..].to_string() } else { a };
            let r = if n == "replaceAll" {
                if lit == "\\s+" || lit == "\\s" { text.split_whitespace().collect::<Vec<_>>().join(&b) } else { text.replace(lit.as_str(), &b) }
            } else {
                text.replacen(lit.as_str(), &b, 1)
            };
            s(vm, &r)
        }
        "split" => {
            let re = arg_s(vm, 0)?;
            let limit = if c.param_count() > 1 { c.int(1) } else { 0 };
            let parts = split_java(&text, &re, limit);
            str_array(vm, &parts) as u64
        }
        "compareTo" => {
            let t = arg_s(vm, 0)?;
            utf16_cmp(&text, &t) as u32 as u64
        }
        "compareToIgnoreCase" => {
            let t = arg_s(vm, 0)?;
            utf16_cmp(&text.to_lowercase(), &t.to_lowercase()) as u32 as u64
        }
        "toCharArray" => {
            let data = text.encode_utf16().map(|u| u as u64).collect();
            vm.heap.new_array("[C", data) as u64
        }
        "getBytes" => {
            let data = text.bytes().map(|b| b as i8 as i32 as u32 as u64).collect();
            vm.heap.new_array("[B", data) as u64
        }
        "matches" => {
            let re = arg_s(vm, 0)?;
            let ok = match re.as_str() {
                "\\d+" | "[0-9]+" => !text.is_empty() && text.chars().all(|ch| ch.is_ascii_digit()),
                "-?\\d+" => text.trim_start_matches('-').chars().all(|ch| ch.is_ascii_digit()) && !text.trim_start_matches('-').is_empty(),
                _ => *text == *re,
            };
            ok as u64
        }
        "repeat" => s(vm, &text.repeat(c.int(0).max(0) as usize)),
        "regionMatches" => {
            let (ic, base) = if c.param_char(0) == b'Z' { (c.int(0) != 0, 1) } else { (false, 0) };
            let toff = c.int(base) as usize;
            let other = arg_s(vm, base + 1)?;
            let ooff = c.int(base + 2) as usize;
            let len = c.int(base + 3) as usize;
            let (a, b) = (utf16(&text), utf16(&other));
            if toff + len > a.len() || ooff + len > b.len() {
                0
            } else {
                let (x, y) = (String::from_utf16_lossy(&a[toff..toff + len]), String::from_utf16_lossy(&b[ooff..ooff + len]));
                (if ic { x.to_lowercase() == y.to_lowercase() } else { x == y }) as u64
            }
        }
        "chars" | "lines" | "codePoints" => return Ok(None),
        "format" | "formatted" => {
            let arr = c.obj(c.param_count().saturating_sub(1));
            let items = list_items(vm, arr);
            let r = java_format(vm, &text, &items)?;
            s(vm, &r)
        }
        _ => return Ok(None),
    }))
}

fn builder_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    let cur = |vm: &Vm| -> String {
        match vm.heap.get(this).map(|o| &o.native) {
            Some(Native::Builder(b)) => b.clone(),
            _ => String::new(),
        }
    };
    let set = |vm: &mut Vm, v: String| {
        if let Some(o) = vm.heap.get_mut(this) {
            o.native = Native::Builder(v);
        }
    };
    Ok(Some(match &*c.name {
        "append" => {
            let t = if c.param_count() == 3 {
                let full = vm.str_of(c.obj(0))?;
                let u = utf16(&full);
                let (a, b) = (c.int(1).max(0) as usize, (c.int(2).max(0) as usize).min(u.len()));
                String::from_utf16_lossy(&u[a.min(b)..b])
            } else {
                arg_to_string(vm, c, 0)?
            };
            if let Some(Native::Builder(b)) = vm.heap.get_mut(this).map(|o| &mut o.native) {
                b.push_str(&t);
            }
            this as u64
        }
        "toString" => {
            let t = cur(vm);
            s(vm, &t)
        }
        "length" => cur(vm).encode_utf16().count() as u64,
        "isEmpty" => cur(vm).is_empty() as u64,
        "charAt" => utf16(&cur(vm)).get(c.int(0) as usize).copied().unwrap_or(0) as u64,
        "insert" => {
            let t = arg_to_string(vm, c, 1)?;
            let mut u = utf16(&cur(vm));
            let at = (c.int(0).max(0) as usize).min(u.len());
            let ins = utf16(&t);
            u.splice(at..at, ins);
            set(vm, String::from_utf16_lossy(&u));
            this as u64
        }
        "reverse" => {
            let t: String = cur(vm).chars().rev().collect();
            set(vm, t);
            this as u64
        }
        "setLength" => {
            let mut u = utf16(&cur(vm));
            u.resize(c.int(0).max(0) as usize, 0);
            set(vm, String::from_utf16_lossy(&u));
            0
        }
        "deleteCharAt" => {
            let mut u = utf16(&cur(vm));
            let i = c.int(0) as usize;
            if i < u.len() {
                u.remove(i);
            }
            set(vm, String::from_utf16_lossy(&u));
            this as u64
        }
        "delete" | "replace" => {
            let mut u = utf16(&cur(vm));
            let a = (c.int(0).max(0) as usize).min(u.len());
            let b = (c.int(1).max(0) as usize).clamp(a, u.len());
            let rep = if &*c.name == "replace" { utf16(&vm.str_of(c.obj(2))?) } else { Vec::new() };
            u.splice(a..b, rep);
            set(vm, String::from_utf16_lossy(&u));
            this as u64
        }
        "setCharAt" => {
            let mut u = utf16(&cur(vm));
            let i = c.int(0) as usize;
            if i < u.len() {
                u[i] = c.int(1) as u16;
            }
            set(vm, String::from_utf16_lossy(&u));
            0
        }
        "indexOf" | "lastIndexOf" | "substring" | "subSequence" | "contains" | "startsWith" | "endsWith" => {
            let t: Rc<str> = Rc::from(cur(vm));
            return string_call(vm, c, t);
        }
        "capacity" => 16,
        "ensureCapacity" | "trimToSize" => 0,
        _ => return Ok(None),
    }))
}

fn box_call(vm: &mut Vm, c: &NativeCall, k: BoxKind, v: u64) -> VmResult<Option<u64>> {
    Ok(Some(match &*c.name {
        "intValue" | "shortValue" | "byteValue" => box_i64(k, v) as i32 as u32 as u64,
        "longValue" => box_i64(k, v) as u64,
        "floatValue" => (box_f64(k, v) as f32).to_bits() as u64,
        "doubleValue" => box_f64(k, v).to_bits(),
        "booleanValue" | "charValue" => v,
        "toString" => {
            let t = box_to_string(k, v);
            s(vm, &t)
        }
        "hashCode" => match k {
            BoxKind::Long => (v ^ (v >> 32)) as u32 as u64,
            BoxKind::Double => (v ^ (v >> 32)) as u32 as u64,
            BoxKind::Bool => if v != 0 { 1231 } else { 1237 },
            _ => v as u32 as u64,
        },
        "equals" => (unbox(vm, c.obj(0)) == Some((k, v))) as u64,
        "compareTo" => {
            let o = unbox(vm, c.obj(0)).map(|(k2, v2)| box_f64(k2, v2)).unwrap_or(0.0);
            box_f64(k, v).partial_cmp(&o).map(|x| x as i32).unwrap_or(0) as u32 as u64
        }
        "isNaN" => box_f64(k, v).is_nan() as u64,
        "isInfinite" => box_f64(k, v).is_infinite() as u64,
        _ => return Ok(None),
    }))
}

fn is_set(class: &str) -> bool {
    class.ends_with("Set;")
}

fn list_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    let class = vm.heap.class_of(this).unwrap_or_else(|| Rc::from(""));
    let items = |vm: &Vm| list_items(vm, this);
    let set_items = |vm: &mut Vm, v: Vec<u32>| {
        if let Some(o) = vm.heap.get_mut(this) {
            o.native = Native::List(v);
        }
    };
    let k = &*c.key;
    let stack_like = &*class == "Ljava/util/Stack;";
    let oob = |vm: &mut Vm, i: i32, n: usize| vm.throw_new("Ljava/lang/IndexOutOfBoundsException;", &format!("Index: {i}, Size: {n}"));
    let empty = |vm: &mut Vm| vm.throw_new("Ljava/util/NoSuchElementException;", "");
    Ok(Some(match &*c.name {
        "add" | "addLast" | "offer" | "offerLast" | "addElement" | "push" if c.param_count() == 1 => {
            let v = c.obj(0);
            let mut it = items(vm);
            if is_set(&class) {
                for &x in &it {
                    if fast_equals(vm, x, v)? {
                        return Ok(Some(0));
                    }
                }
            }
            if (&*c.name == "push" && !stack_like) || false {
                it.insert(0, v);
            } else {
                it.push(v);
            }
            if &*class == "Ljava/util/TreeSet;" {
                sort_refs(vm, &mut it, 0)?;
            }
            set_items(vm, it);
            if k.ends_with(")Z") { 1 } else if &*c.name == "push" && stack_like { v as u64 } else { 0 }
        }
        "add" | "insertElementAt" => {
            let (idx, v) = if c.param_char(0) == b'I' { (c.int(0), c.obj(1)) } else { (c.int(1), c.obj(0)) };
            let mut it = items(vm);
            if idx < 0 || idx as usize > it.len() {
                let n = it.len();
                return Err(oob(vm, idx, n));
            }
            it.insert(idx as usize, v);
            set_items(vm, it);
            0
        }
        "addFirst" | "offerFirst" => {
            let mut it = items(vm);
            it.insert(0, c.obj(0));
            set_items(vm, it);
            (k.ends_with(")Z")) as u64
        }
        "addAll" => {
            let (idx, src) = if c.param_count() == 2 { (Some(c.int(0)), c.obj(1)) } else { (None, c.obj(0)) };
            let new = collect_items(vm, src)?;
            let mut it = items(vm);
            let changed = !new.is_empty();
            match idx {
                Some(i) => {
                    let at = (i.max(0) as usize).min(it.len());
                    it.splice(at..at, new);
                }
                None => {
                    for v in new {
                        if is_set(&class) {
                            let mut dup = false;
                            for &x in &it {
                                if fast_equals(vm, x, v)? {
                                    dup = true;
                                    break;
                                }
                            }
                            if dup {
                                continue;
                            }
                        }
                        it.push(v);
                    }
                }
            }
            set_items(vm, it);
            changed as u64
        }
        "get" | "elementAt" => {
            let it = items(vm);
            let i = c.int(0);
            match it.get(i as usize).filter(|_| i >= 0) {
                Some(v) => *v as u64,
                None => return Err(oob(vm, i, it.len())),
            }
        }
        "set" => {
            let mut it = items(vm);
            let i = c.int(0);
            if i < 0 || i as usize >= it.len() {
                let n = it.len();
                return Err(oob(vm, i, n));
            }
            let old = std::mem::replace(&mut it[i as usize], c.obj(1));
            set_items(vm, it);
            old as u64
        }
        "size" => items(vm).len() as u64,
        "isEmpty" | "empty" => items(vm).is_empty() as u64,
        "clear" | "removeAllElements" => {
            set_items(vm, Vec::new());
            0
        }
        "contains" | "indexOf" | "lastIndexOf" => {
            let it = items(vm);
            let v = c.obj(0);
            let mut found = -1i32;
            let order: Vec<usize> = if &*c.name == "lastIndexOf" { (0..it.len()).rev().collect() } else { (0..it.len()).collect() };
            for i in order {
                if fast_equals(vm, it[i], v)? {
                    found = i as i32;
                    break;
                }
            }
            if &*c.name == "contains" { (found >= 0) as u64 } else { found as u32 as u64 }
        }
        "containsAll" => {
            let want = collect_items(vm, c.obj(0))?;
            let it = items(vm);
            let mut all = true;
            for w in want {
                let mut f = false;
                for &x in &it {
                    if fast_equals(vm, x, w)? {
                        f = true;
                        break;
                    }
                }
                all &= f;
            }
            all as u64
        }
        "remove" if k == "remove(I)Ljava/lang/Object;" => {
            let mut it = items(vm);
            let i = c.int(0);
            if i < 0 || i as usize >= it.len() {
                let n = it.len();
                return Err(oob(vm, i, n));
            }
            let v = it.remove(i as usize);
            set_items(vm, it);
            v as u64
        }
        "remove" | "removeElement" | "removeFirstOccurrence" if c.param_count() == 1 => {
            let mut it = items(vm);
            let v = c.obj(0);
            let mut pos = None;
            for (i, &x) in it.iter().enumerate() {
                if fast_equals(vm, x, v)? {
                    pos = Some(i);
                    break;
                }
            }
            if let Some(p) = pos {
                it.remove(p);
                set_items(vm, it);
            }
            pos.is_some() as u64
        }
        "remove" | "removeFirst" | "poll" | "pollFirst" | "pop" => {
            let mut it = items(vm);
            if it.is_empty() {
                if c.name.starts_with("poll") {
                    return Ok(Some(0));
                }
                return Err(empty(vm));
            }
            let v = if stack_like { it.pop().unwrap_or(0) } else { it.remove(0) };
            set_items(vm, it);
            v as u64
        }
        "removeLast" | "pollLast" => {
            let mut it = items(vm);
            let v = it.pop();
            set_items(vm, it);
            match v {
                Some(v) => v as u64,
                None if &*c.name == "pollLast" => 0,
                None => return Err(empty(vm)),
            }
        }
        "peek" | "peekFirst" | "element" | "getFirst" | "firstElement" | "first" => {
            let it = items(vm);
            let v = if stack_like && &*c.name == "peek" { it.last() } else { it.first() };
            match v {
                Some(v) => *v as u64,
                None if c.name.starts_with("peek") => 0,
                None => return Err(empty(vm)),
            }
        }
        "peekLast" | "getLast" | "lastElement" | "last" => match items(vm).last() {
            Some(v) => *v as u64,
            None if &*c.name == "peekLast" => 0,
            None => return Err(empty(vm)),
        },
        "removeAll" | "retainAll" => {
            let other = collect_items(vm, c.obj(0))?;
            let it = items(vm);
            let keep_if_in = &*c.name == "retainAll";
            let mut out = Vec::new();
            for x in it.iter().copied() {
                let mut inside = false;
                for &o in &other {
                    if fast_equals(vm, x, o)? {
                        inside = true;
                        break;
                    }
                }
                if inside == keep_if_in {
                    out.push(x);
                }
            }
            let changed = out.len() != it.len();
            set_items(vm, out);
            changed as u64
        }
        "iterator" | "listIterator" | "descendingIterator" => {
            let mut it = items(vm);
            if &*c.name == "descendingIterator" {
                it.reverse();
            }
            let cl = vm.heap.intern_class("Ljava/util/Iterator;");
            vm.heap.alloc(cl, Native::Iter { items: it, pos: 0, src: this }) as u64
        }
        "toArray" => {
            let it = items(vm);
            let cls = if c.param_count() == 1 { vm.heap.class_of(c.obj(0)).map(|x| x.to_string()).unwrap_or_else(|| "[Ljava/lang/Object;".into()) } else { "[Ljava/lang/Object;".into() };
            vm.heap.new_array(&cls, it.into_iter().map(|x| x as u64).collect()) as u64
        }
        "subList" => {
            let it = items(vm);
            let (a, b) = (c.int(0).max(0) as usize, (c.int(1).max(0) as usize).min(it.len()));
            new_list(vm, "Ljava/util/ArrayList;", it[a.min(b)..b].to_vec()) as u64
        }
        "sort" => {
            let mut it = items(vm);
            sort_refs(vm, &mut it, c.obj(0))?;
            set_items(vm, it);
            0
        }
        "forEach" => {
            for x in items(vm) {
                vm.call_virtual(c.obj(0), "accept(Ljava/lang/Object;)V", &[x])?;
            }
            0
        }
        "removeIf" => {
            let it = items(vm);
            let mut out = Vec::new();
            for x in it.iter().copied() {
                if vm.call_virtual(c.obj(0), "test(Ljava/lang/Object;)Z", &[x])? == 0 {
                    out.push(x);
                }
            }
            let changed = out.len() != it.len();
            set_items(vm, out);
            changed as u64
        }
        "replaceAll" => {
            let mut it = items(vm);
            for x in it.iter_mut() {
                *x = vm.call_virtual(c.obj(0), "apply(Ljava/lang/Object;)Ljava/lang/Object;", &[*x])? as u32;
            }
            set_items(vm, it);
            0
        }
        "toString" => {
            let mut parts = Vec::new();
            for x in items(vm) {
                parts.push(if x == this { "(this Collection)".into() } else { vm.str_of(x)? });
            }
            s(vm, &format!("[{}]", parts.join(", ")))
        }
        "hashCode" => {
            let mut h: i32 = 1;
            for x in items(vm) {
                h = h.wrapping_mul(31).wrapping_add(vm.jhash(x)?);
            }
            h as u32 as u64
        }
        "equals" => {
            let other = c.obj(0);
            if !matches!(vm.heap.get(other).map(|o| &o.native), Some(Native::List(_))) {
                return Ok(Some(0));
            }
            let (a, b) = (items(vm), list_items(vm, other));
            if a.len() != b.len() {
                return Ok(Some(0));
            }
            for (x, y) in a.into_iter().zip(b) {
                if !fast_equals(vm, x, y)? {
                    return Ok(Some(0));
                }
            }
            1
        }
        "ensureCapacity" | "trimToSize" => 0,
        "search" => {
            let it = items(vm);
            let mut r = -1i32;
            for (i, &x) in it.iter().rev().enumerate() {
                if fast_equals(vm, x, c.obj(0))? {
                    r = i as i32 + 1;
                    break;
                }
            }
            r as u32 as u64
        }
        _ => return Ok(None),
    }))
}

fn map_find(vm: &mut Vm, pairs: &[(u32, u32)], key: u32) -> VmResult<Option<usize>> {
    for (i, (k, _)) in pairs.iter().enumerate() {
        if fast_equals(vm, *k, key)? {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

fn map_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    let class = vm.heap.class_of(this).unwrap_or_else(|| Rc::from(""));
    let pairs = |vm: &Vm| match vm.heap.get(this).map(|o| &o.native) {
        Some(Native::Map(m)) => m.clone(),
        _ => Vec::new(),
    };
    let set_pairs = |vm: &mut Vm, v: Vec<(u32, u32)>| {
        if let Some(o) = vm.heap.get_mut(this) {
            o.native = Native::Map(v);
        }
    };
    let sorted = &*class == "Ljava/util/TreeMap;";
    Ok(Some(match &*c.name {
        "put" | "putIfAbsent" => {
            let (key, val) = (c.obj(0), c.obj(1));
            let mut m = pairs(vm);
            let r = match map_find(vm, &m, key)? {
                Some(i) => {
                    let old = m[i].1;
                    if &*c.name == "put" || old == 0 {
                        m[i].1 = val;
                    }
                    old
                }
                None => {
                    m.push((key, val));
                    if sorted {
                        let mut keys: Vec<u32> = m.iter().map(|p| p.0).collect();
                        sort_refs(vm, &mut keys, 0)?;
                        let old = m.clone();
                        m = keys.into_iter().map(|k| *old.iter().find(|p| p.0 == k).unwrap_or(&(k, 0))).collect();
                    }
                    0
                }
            };
            set_pairs(vm, m);
            r as u64
        }
        "get" | "getOrDefault" => {
            let m = pairs(vm);
            match map_find(vm, &m, c.obj(0))? {
                Some(i) => m[i].1 as u64,
                None if &*c.name == "getOrDefault" => c.obj(1) as u64,
                None => 0,
            }
        }
        "containsKey" => {
            let m = pairs(vm);
            map_find(vm, &m, c.obj(0))?.is_some() as u64
        }
        "containsValue" => {
            let m = pairs(vm);
            let mut f = false;
            for (_, v) in m {
                if fast_equals(vm, v, c.obj(0))? {
                    f = true;
                    break;
                }
            }
            f as u64
        }
        "remove" => {
            let mut m = pairs(vm);
            match map_find(vm, &m, c.obj(0))? {
                Some(i) => {
                    let (_, v) = m.remove(i);
                    set_pairs(vm, m);
                    v as u64
                }
                None => 0,
            }
        }
        "size" => pairs(vm).len() as u64,
        "isEmpty" => pairs(vm).is_empty() as u64,
        "clear" => {
            set_pairs(vm, Vec::new());
            0
        }
        "keySet" | "navigableKeySet" => {
            let keys = pairs(vm).into_iter().map(|p| p.0).collect();
            new_list(vm, "Ljava/util/LinkedHashSet;", keys) as u64
        }
        "values" => {
            let vals = pairs(vm).into_iter().map(|p| p.1).collect();
            new_list(vm, "Ljava/util/ArrayList;", vals) as u64
        }
        "entrySet" => {
            let mut entries = Vec::new();
            for (k, v) in pairs(vm) {
                let e = vm.heap.new_obj("Ljava/util/AbstractMap$SimpleEntry;");
                vm.heap.set_field(e, Rc::from("$k"), k as u64);
                vm.heap.set_field(e, Rc::from("$v"), v as u64);
                vm.heap.set_field(e, Rc::from("$map"), this as u64);
                entries.push(e);
            }
            new_list(vm, "Ljava/util/LinkedHashSet;", entries) as u64
        }
        "putAll" => {
            let src = c.obj(0);
            let other = match vm.heap.get(src).map(|o| &o.native) {
                Some(Native::Map(m)) => m.clone(),
                _ => Vec::new(),
            };
            let mut m = pairs(vm);
            for (k, v) in other {
                match map_find(vm, &m, k)? {
                    Some(i) => m[i].1 = v,
                    None => m.push((k, v)),
                }
            }
            set_pairs(vm, m);
            0
        }
        "forEach" => {
            for (k, v) in pairs(vm) {
                vm.call_virtual(c.obj(0), "accept(Ljava/lang/Object;Ljava/lang/Object;)V", &[k, v])?;
            }
            0
        }
        "computeIfAbsent" => {
            let mut m = pairs(vm);
            let key = c.obj(0);
            match map_find(vm, &m, key)? {
                Some(i) if m[i].1 != 0 => m[i].1 as u64,
                found => {
                    let v = vm.call_virtual(c.obj(1), "apply(Ljava/lang/Object;)Ljava/lang/Object;", &[key])? as u32;
                    if v != 0 {
                        m = pairs(vm);
                        match found {
                            Some(i) if i < m.len() => m[i].1 = v,
                            _ => m.push((key, v)),
                        }
                        set_pairs(vm, m);
                    }
                    v as u64
                }
            }
        }
        "merge" => {
            let (key, val, f) = (c.obj(0), c.obj(1), c.obj(2));
            let m = pairs(vm);
            let idx = map_find(vm, &m, key)?;
            let newv = match idx.map(|i| m[i].1).filter(|v| *v != 0) {
                Some(old) => vm.call_virtual(f, "apply(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", &[old, val])? as u32,
                None => val,
            };
            let mut m = pairs(vm);
            match map_find(vm, &m, key)? {
                Some(i) => m[i].1 = newv,
                None => m.push((key, newv)),
            }
            set_pairs(vm, m);
            newv as u64
        }
        "firstKey" | "lastKey" => {
            let m = pairs(vm);
            let p = if &*c.name == "firstKey" { m.first() } else { m.last() };
            match p {
                Some(p) => p.0 as u64,
                None => return Err(vm.throw_new("Ljava/util/NoSuchElementException;", "")),
            }
        }
        "toString" => {
            let mut parts = Vec::new();
            for (k, v) in pairs(vm) {
                parts.push(format!("{}={}", vm.str_of(k)?, vm.str_of(v)?));
            }
            s(vm, &format!("{{{}}}", parts.join(", ")))
        }
        "hashCode" => {
            let mut h: i32 = 0;
            for (k, v) in pairs(vm) {
                h = h.wrapping_add(vm.jhash(k)? ^ vm.jhash(v)?);
            }
            h as u32 as u64
        }
        "equals" => (c.obj(0) == this) as u64,
        _ => return Ok(None),
    }))
}

pub fn by_receiver(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    enum K {
        Str(Rc<str>),
        Builder,
        Boxed(BoxKind, u64),
        List,
        Map,
        Iter,
        Class(Rc<str>),
        Array,
        Random,
        Other(Rc<str>),
    }
    let kind = {
        let Some(o) = vm.heap.get(this) else { return Ok(None) };
        match &o.native {
            Native::Str(t) => K::Str(t.clone()),
            Native::Builder(_) => K::Builder,
            Native::Boxed(v) => match box_kind(&o.class) {
                Some(k) => K::Boxed(k, *v),
                None => K::Other(o.class.clone()),
            },
            Native::List(_) => K::List,
            Native::Map(_) => K::Map,
            Native::Iter { .. } => K::Iter,
            Native::Class(n) => K::Class(n.clone()),
            Native::Array(_) => K::Array,
            Native::Random(_) => K::Random,
            _ => K::Other(o.class.clone()),
        }
    };
    match kind {
        K::Str(t) => string_call(vm, c, t),
        K::Builder => builder_call(vm, c),
        K::Boxed(k, v) => box_call(vm, c, k, v),
        K::List => list_call(vm, c),
        K::Map => map_call(vm, c),
        K::Iter => {
            let (items, pos, src) = match vm.heap.get(this).map(|o| &o.native) {
                Some(Native::Iter { items, pos, src }) => (items.clone(), *pos, *src),
                _ => return Ok(None),
            };
            Ok(Some(match &*c.name {
                "hasNext" => (pos < items.len()) as u64,
                "next" => {
                    let Some(v) = items.get(pos).copied() else {
                        return Err(vm.throw_new("Ljava/util/NoSuchElementException;", ""));
                    };
                    if let Some(Native::Iter { pos, .. }) = vm.heap.get_mut(this).map(|o| &mut o.native) {
                        *pos += 1;
                    }
                    v as u64
                }
                "remove" => {
                    if pos > 0 {
                        let victim = items[pos - 1];
                        match vm.heap.get_mut(src).map(|o| &mut o.native) {
                            Some(Native::List(l)) => {
                                if let Some(i) = l.iter().position(|&x| x == victim) {
                                    l.remove(i);
                                }
                            }
                            Some(Native::Map(m)) => {
                                if let Some(i) = m.iter().position(|p| p.0 == victim) {
                                    m.remove(i);
                                }
                            }
                            _ => {}
                        }
                    }
                    0
                }
                _ => return Ok(None),
            }))
        }
        K::Class(name) => Ok(Some(match &*c.name {
            "getName" | "getCanonicalName" | "getTypeName" => {
                let n = if name.starts_with('L') { pretty_class(&name) } else { name.to_string() };
                s(vm, &n)
            }
            "getSimpleName" => {
                let p = pretty_class(&name);
                let simple = p.rsplit(['.', '$']).next().unwrap_or(&p).to_string();
                s(vm, &simple)
            }
            "toString" => {
                let n = format!("class {}", pretty_class(&name));
                s(vm, &n)
            }
            "hashCode" => this as u64,
            "equals" => (this == c.obj(0)) as u64,
            "isInstance" => vm.instance_of(c.obj(0), &name) as u64,
            "isAssignableFrom" => match vm.heap.get(c.obj(0)).map(|o| &o.native) {
                Some(Native::Class(other)) => {
                    let o = other.clone();
                    vm.is_assignable(&o, &name) as u64
                }
                _ => 0,
            },
            "desiredAssertionStatus" | "isInterface" | "isArray" | "isPrimitive" | "isEnum" => 0,
            "newInstance" => vm.construct(&name, "<init>()V", &[])? as u64,
            "getSuperclass" => match vm.classes.get(&name).and_then(|cl| cl.super_name.clone()) {
                Some(sup) => vm.class_object(&sup) as u64,
                None => 0,
            },
            "getGenericSuperclass" => generic_superclass_obj(vm, &name),
            "getResourceAsStream" => resource_stream(vm, &name, c.obj(0)) as u64,
            "getClassLoader" => {
                let key: Rc<str> = Rc::from("Ljava/lang/ClassLoader;->app");
                if let Some(v) = vm.statics.get(&key).copied() {
                    v
                } else {
                    let o = vm.heap.new_obj("Ljava/lang/ClassLoader;") as u64;
                    vm.statics.insert(key, o);
                    o
                }
            }
            "getDeclaredMethod" | "getMethod" | "getDeclaredConstructor" | "getConstructor" => {
                let m = vm.heap.new_obj("Ljava/lang/reflect/Method;");
                vm.heap.set_field(m, Rc::from("$name"), c.obj(0) as u64);
                vm.heap.set_field(m, Rc::from("$class"), this as u64);
                m as u64
            }
            "getDeclaredField" | "getField" => {
                let m = vm.heap.new_obj("Ljava/lang/reflect/Field;");
                vm.heap.set_field(m, Rc::from("$name"), c.obj(0) as u64);
                vm.heap.set_field(m, Rc::from("$class"), this as u64);
                m as u64
            }
            "cast" => c.obj(0) as u64,
            _ => return Ok(None),
        })),
        K::Array => Ok(match &*c.name {
            "clone" => {
                let class = vm.heap.class_of(this).unwrap_or_else(|| Rc::from("[Ljava/lang/Object;"));
                let data = vm.heap.array(this).cloned().unwrap_or_default();
                Some(vm.heap.alloc(class, Native::Array(data)) as u64)
            }
            _ => None,
        }),
        K::Random => {
            let mut seed = match vm.heap.get(this).map(|o| &o.native) {
                Some(Native::Random(sd)) => *sd,
                _ => 0,
            };
            let r = match &*c.key {
                "nextInt()I" => Some(java_random_next(&mut seed, 32) as u32 as u64),
                "nextInt(I)I" => {
                    let b = c.int(0);
                    if b <= 0 {
                        return Err(vm.throw_new("Ljava/lang/IllegalArgumentException;", "bound must be positive"));
                    }
                    Some(random_next_int(&mut seed, b) as u32 as u64)
                }
                "nextInt(II)I" => {
                    let (lo, hi) = (c.int(0), c.int(1));
                    Some((lo + random_next_int(&mut seed, (hi - lo).max(1))) as u32 as u64)
                }
                "nextLong()J" => {
                    let hi = java_random_next(&mut seed, 32) as i64;
                    let lo = java_random_next(&mut seed, 32) as i64;
                    Some(((hi << 32).wrapping_add(lo)) as u64)
                }
                "nextDouble()D" => Some(random_next_double(&mut seed).to_bits()),
                "nextFloat()F" => Some(((java_random_next(&mut seed, 24) as f32) / (1u32 << 24) as f32).to_bits() as u64),
                "nextBoolean()Z" => Some((java_random_next(&mut seed, 1) != 0) as u64),
                "nextGaussian()D" => {
                    let (u1, u2) = (random_next_double(&mut seed).max(1e-12), random_next_double(&mut seed));
                    Some(((-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()).to_bits())
                }
                "setSeed(J)V" => {
                    seed = random_seed(c.long(0));
                    Some(0)
                }
                _ => None,
            };
            if let Some(o) = vm.heap.get_mut(this) {
                o.native = Native::Random(seed);
            }
            Ok(r)
        }
        K::Other(class) => other_receiver(vm, c, &class),
    }
}

fn other_receiver(vm: &mut Vm, c: &NativeCall, class: &str) -> VmResult<Option<u64>> {
    let this = c.this();
    let n = &*c.name;
    match class {
        "Ljava/io/PrintStream;" => {
            if n == "println" || n == "print" || n == "printf" || n == "format" {
                let text = if n == "printf" || n == "format" {
                    let f = vm.str_of(c.obj(c.param_count().saturating_sub(2)))?;
                    let items = list_items(vm, c.obj(c.param_count().saturating_sub(1)));
                    java_format(vm, &f, &items)?
                } else if c.param_count() == 0 {
                    String::new()
                } else {
                    arg_to_string(vm, c, 0)?
                };
                let err = vm.heap.field(this, "$err") != 0;
                vm.fw.stdout_buf.push_str(&text);
                if n == "println" {
                    vm.fw.stdout_buf.push('\n');
                }
                while let Some(p) = vm.fw.stdout_buf.find('\n') {
                    let line: String = vm.fw.stdout_buf.drain(..=p).collect();
                    vm.fw.log(if err { 'W' } else { 'I' }, if err { "System.err" } else { "System.out" }, line.trim_end_matches('\n'));
                }
                return Ok(Some(if n == "printf" || n == "format" { this as u64 } else { 0 }));
            }
            if n == "flush" || n == "close" {
                return Ok(Some(0));
            }
            Ok(None)
        }
        "Ljava/util/AbstractMap$SimpleEntry;" => Ok(Some(match n {
            "getKey" => vm.heap.field(this, "$k"),
            "getValue" => vm.heap.field(this, "$v"),
            "setValue" => {
                let old = vm.heap.field(this, "$v");
                let (k, m) = (vm.heap.field(this, "$k") as u32, vm.heap.field(this, "$map") as u32);
                vm.heap.set_field(this, Rc::from("$v"), c.obj(0) as u64);
                if let Some(Native::Map(pairs)) = vm.heap.get_mut(m).map(|o| &mut o.native) {
                    if let Some(p) = pairs.iter_mut().find(|p| p.0 == k) {
                        p.1 = c.obj(0);
                    }
                }
                old
            }
            "toString" => {
                let t = format!("{}={}", vm.str_of(vm.heap.field(this, "$k") as u32)?, vm.str_of(vm.heap.field(this, "$v") as u32)?);
                s(vm, &t)
            }
            "hashCode" => (vm.jhash(vm.heap.field(this, "$k") as u32)? ^ vm.jhash(vm.heap.field(this, "$v") as u32)?) as u32 as u64,
            _ => return Ok(None),
        })),
        c2 if c2.starts_with("Ljava/util/concurrent/atomic/Atomic") || c2 == "Ljava/lang/ref/WeakReference;" || c2 == "Ljava/lang/ref/SoftReference;" => {
            let wide = c2.ends_with("AtomicLong;");
            let get = |vm: &Vm| vm.heap.field(this, "$v");
            let put = |vm: &mut Vm, v: u64| vm.heap.set_field(this, Rc::from("$v"), v);
            let arg = |i: usize| if wide { c.long(i) as u64 } else { c.int(i) as u32 as u64 };
            let add = |x: u64, d: i64| if wide { (x as i64).wrapping_add(d) as u64 } else { (x as u32 as i32).wrapping_add(d as i32) as u32 as u64 };
            Ok(Some(match n {
                "<init>" => {
                    put(vm, if c.param_count() > 0 { arg(0) } else { 0 });
                    0
                }
                "get" | "intValue" | "longValue" | "getPlain" | "getAcquire" => get(vm),
                "set" | "lazySet" | "setPlain" => {
                    put(vm, arg(0));
                    0
                }
                "getAndSet" => {
                    let o = get(vm);
                    put(vm, arg(0));
                    o
                }
                "incrementAndGet" | "decrementAndGet" | "addAndGet" => {
                    let d = match n {
                        "incrementAndGet" => 1,
                        "decrementAndGet" => -1,
                        _ => {
                            if wide { c.long(0) } else { c.int(0) as i64 }
                        }
                    };
                    let v = add(get(vm), d);
                    put(vm, v);
                    v
                }
                "getAndIncrement" | "getAndDecrement" | "getAndAdd" => {
                    let d = match n {
                        "getAndIncrement" => 1,
                        "getAndDecrement" => -1,
                        _ => {
                            if wide { c.long(0) } else { c.int(0) as i64 }
                        }
                    };
                    let o = get(vm);
                    put(vm, add(o, d));
                    o
                }
                "compareAndSet" | "weakCompareAndSet" => {
                    if get(vm) == arg(0) {
                        put(vm, arg(1));
                        1
                    } else {
                        0
                    }
                }
                "toString" => {
                    let t = if wide { (get(vm) as i64).to_string() } else { (get(vm) as u32 as i32).to_string() };
                    s(vm, &t)
                }
                "clear" => {
                    put(vm, 0);
                    0
                }
                _ => return Ok(None),
            }))
        }
        _ => Ok(None),
    }
}

/// Static methods and constructors of java.lang / java.util helpers.
pub fn java_util_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let class = &*c.class;
    let n = &*c.name;
    if !c.is_static && class == "Ljava/util/Properties;" {
        return properties_call(vm, c);
    }
    if !c.is_static && class == "Ljava/lang/reflect/ParameterizedType;" {
        let this = c.this();
        return Ok(Some(match n {
            "getActualTypeArguments" => vm.heap.field(this, "$args"),
            "getRawType" => vm.heap.field(this, "$raw"),
            "getOwnerType" => vm.heap.field(this, "$owner"),
            _ => return Ok(None),
        }));
    }
    if !c.is_static && class == "Ljava/lang/reflect/GenericArrayType;" && n == "getGenericComponentType" {
        return Ok(Some(vm.heap.field(c.this(), "$comp")));
    }
    if !c.is_static && class == "Ljava/lang/reflect/TypeVariable;" && n == "getName" {
        return Ok(Some(vm.heap.field(c.this(), "$name")));
    }
    if &*c.name == "<init>" && !c.is_static {
        let this = c.this();
        let native = match class {
            "Ljava/util/ArrayList;" | "Ljava/util/LinkedList;" | "Ljava/util/ArrayDeque;" | "Ljava/util/Stack;" | "Ljava/util/Vector;"
            | "Ljava/util/HashSet;" | "Ljava/util/LinkedHashSet;" | "Ljava/util/TreeSet;" | "Ljava/util/concurrent/CopyOnWriteArrayList;"
            | "Ljava/util/concurrent/CopyOnWriteArraySet;" | "Ljava/util/PriorityQueue;" => {
                let mut items = Vec::new();
                if c.param_count() == 1 && c.param_char(0) == b'L' && !c.param_types()[0].ends_with("Comparator;") {
                    items = collect_items(vm, c.obj(0))?;
                }
                Some(Native::List(items))
            }
            "Ljava/util/HashMap;" | "Ljava/util/LinkedHashMap;" | "Ljava/util/TreeMap;" | "Ljava/util/Hashtable;" | "Ljava/util/concurrent/ConcurrentHashMap;" => {
                let mut pairs = Vec::new();
                if c.param_count() == 1 && c.param_types()[0] == "Ljava/util/Map;" {
                    if let Some(Native::Map(m)) = vm.heap.get(c.obj(0)).map(|o| &o.native) {
                        pairs = m.clone();
                    }
                }
                Some(Native::Map(pairs))
            }
            "Ljava/util/Random;" => {
                let seed = if c.param_count() == 1 {
                    random_seed(c.long(0))
                } else {
                    vm.fw.rng_counter = vm.fw.rng_counter.wrapping_add(0x9E3779B97F4A7C15);
                    random_seed(vm.fw.wall_ms as i64 ^ vm.fw.rng_counter as i64)
                };
                Some(Native::Random(seed))
            }
            "Ljava/lang/ref/WeakReference;" | "Ljava/lang/ref/SoftReference;" => {
                vm.heap.set_field(this, Rc::from("$v"), c.obj(0) as u64);
                return Ok(Some(0));
            }
            k if k.starts_with("Ljava/util/concurrent/atomic/Atomic") => {
                return other_receiver(vm, c, k);
            }
            _ => None,
        };
        if let Some(nv) = native {
            if let Some(o) = vm.heap.get_mut(this) {
                o.native = nv;
            }
            return Ok(Some(0));
        }
        return Ok(None);
    }
    if !c.is_static {
        return Ok(None);
    }
    let r = match class {
        "Ljava/lang/String;" => match n {
            "valueOf" | "copyValueOf" => {
                let t = if c.param_types().first() == Some(&"[C") && c.param_count() == 3 {
                    let arr = vm.heap.array(c.obj(0)).cloned().unwrap_or_default();
                    let units: Vec<u16> = arr.iter().skip(c.int(1) as usize).take(c.int(2) as usize).map(|v| *v as u16).collect();
                    String::from_utf16_lossy(&units)
                } else {
                    arg_to_string(vm, c, 0)?
                };
                s(vm, &t)
            }
            "format" => {
                let base = if c.param_types().first() == Some(&"Ljava/util/Locale;") { 1 } else { 0 };
                let f = vm.str_of(c.obj(base))?;
                let items = list_items(vm, c.obj(base + 1));
                let t = java_format(vm, &f, &items)?;
                s(vm, &t)
            }
            "join" => {
                let sep = vm.str_of(c.obj(0))?;
                let items = collect_items(vm, c.obj(1))?;
                let mut parts = Vec::new();
                for x in items {
                    parts.push(vm.str_of(x)?);
                }
                s(vm, &parts.join(&sep))
            }
            _ => return Ok(None),
        },
        k if box_kind(k).is_some() => {
            let kind = box_kind(k).unwrap_or(BoxKind::Int);
            let p0 = c.param_char(0);
            match n {
                "valueOf" => {
                    let raw = match p0 {
                        b'L' => {
                            let t = vm.str_of(c.obj(0))?;
                            if c.param_count() == 2 && kind != BoxKind::Bool {
                                let radix = c.int(1) as u32;
                                i64::from_str_radix(t.trim(), radix)
                                    .map_err(|_| vm.throw_new("Ljava/lang/NumberFormatException;", &format!("For input string: \"{t}\"")))? as u64
                            } else {
                                parse_box(vm, kind, &t)?
                            }
                        }
                        b'J' | b'D' => c.long(0) as u64,
                        _ => c.int(0) as u32 as u64,
                    };
                    new_box(vm, kind, raw) as u64
                }
                "parseInt" | "parseLong" | "parseShort" | "parseByte" | "parseDouble" | "parseFloat" | "parseBoolean" | "decode" => {
                    let t = vm.str_of(c.obj(0))?;
                    if c.param_count() == 2 {
                        let radix = c.int(1) as u32;
                        let v = i64::from_str_radix(t.trim_start_matches('+'), radix)
                            .map_err(|_| vm.throw_new("Ljava/lang/NumberFormatException;", &format!("For input string: \"{t}\"")))?;
                        if kind == BoxKind::Long { v as u64 } else { v as i32 as u32 as u64 }
                    } else {
                        parse_box(vm, kind, &t)?
                    }
                }
                "toString" => {
                    let t = match p0 {
                        b'J' => {
                            if c.param_count() == 2 { radix_str(c.long(0), c.int(2) as u32) } else { c.long(0).to_string() }
                        }
                        b'D' => java_double(c.double(0)),
                        b'F' => java_float(c.float(0)),
                        b'Z' => (c.int(0) != 0).to_string(),
                        b'C' => char::from_u32(c.int(0) as u32).map(String::from).unwrap_or_default(),
                        _ => {
                            if c.param_count() == 2 { radix_str(c.int(0) as i64, c.int(1) as u32) } else { c.int(0).to_string() }
                        }
                    };
                    s(vm, &t)
                }
                "toHexString" | "toBinaryString" | "toOctalString" => {
                    let v: u64 = if p0 == b'J' { c.long(0) as u64 } else { c.int(0) as u32 as u64 };
                    let t = match n {
                        "toHexString" => format!("{v:x}"),
                        "toBinaryString" => format!("{v:b}"),
                        _ => format!("{v:o}"),
                    };
                    s(vm, &t)
                }
                "compare" => match p0 {
                    b'J' => c.long(0).cmp(&c.long(1)) as i32 as u32 as u64,
                    b'D' => c.double(0).partial_cmp(&c.double(1)).map(|o| o as i32).unwrap_or(0) as u32 as u64,
                    b'F' => c.float(0).partial_cmp(&c.float(1)).map(|o| o as i32).unwrap_or(0) as u32 as u64,
                    _ => c.int(0).cmp(&c.int(1)) as i32 as u32 as u64,
                },
                "max" | "min" | "sum" => match p0 {
                    b'J' => match n {
                        "max" => c.long(0).max(c.long(1)) as u64,
                        "min" => c.long(0).min(c.long(1)) as u64,
                        _ => c.long(0).wrapping_add(c.long(1)) as u64,
                    },
                    b'D' => match n {
                        "max" => c.double(0).max(c.double(1)).to_bits(),
                        "min" => c.double(0).min(c.double(1)).to_bits(),
                        _ => (c.double(0) + c.double(1)).to_bits(),
                    },
                    b'F' => match n {
                        "max" => c.float(0).max(c.float(1)).to_bits() as u64,
                        "min" => c.float(0).min(c.float(1)).to_bits() as u64,
                        _ => (c.float(0) + c.float(1)).to_bits() as u64,
                    },
                    _ => match n {
                        "max" => c.int(0).max(c.int(1)) as u32 as u64,
                        "min" => c.int(0).min(c.int(1)) as u32 as u64,
                        _ => c.int(0).wrapping_add(c.int(1)) as u32 as u64,
                    },
                },
                "hashCode" => match p0 {
                    b'J' | b'D' => {
                        let v = c.long(0) as u64;
                        (v ^ (v >> 32)) as u32 as u64
                    }
                    b'Z' => if c.int(0) != 0 { 1231 } else { 1237 },
                    _ => c.int(0) as u32 as u64,
                },
                "isNaN" => (if p0 == b'F' { c.float(0).is_nan() } else { c.double(0).is_nan() }) as u64,
                "isInfinite" => (if p0 == b'F' { c.float(0).is_infinite() } else { c.double(0).is_infinite() }) as u64,
                "isFinite" => (if p0 == b'F' { c.float(0).is_finite() } else { c.double(0).is_finite() }) as u64,
                "doubleToLongBits" | "doubleToRawLongBits" | "longBitsToDouble" => c.long(0) as u64,
                "floatToIntBits" | "floatToRawIntBits" | "intBitsToFloat" => c.int(0) as u32 as u64,
                "signum" => c.int(0).signum() as u32 as u64,
                "bitCount" => (if p0 == b'J' { c.long(0).count_ones() } else { c.int(0).count_ones() }) as u64,
                "numberOfLeadingZeros" => c.int(0).leading_zeros() as u64,
                "numberOfTrailingZeros" => c.int(0).trailing_zeros() as u64,
                "reverse" => c.int(0).reverse_bits() as u32 as u64,
                "highestOneBit" => {
                    let v = c.int(0) as u32;
                    if v == 0 { 0 } else { (1u32 << (31 - v.leading_zeros())) as u64 }
                }
                "isDigit" | "isLetter" | "isLetterOrDigit" | "isWhitespace" | "isSpaceChar" | "isUpperCase" | "isLowerCase" | "isAlphabetic" => {
                    let ch = char::from_u32(c.int(0) as u32).unwrap_or('\0');
                    (match n {
                        "isDigit" => ch.is_numeric(),
                        "isLetter" | "isAlphabetic" => ch.is_alphabetic(),
                        "isLetterOrDigit" => ch.is_alphanumeric(),
                        "isWhitespace" | "isSpaceChar" => ch.is_whitespace(),
                        "isUpperCase" => ch.is_uppercase(),
                        _ => ch.is_lowercase(),
                    }) as u64
                }
                "toUpperCase" | "toLowerCase" | "toTitleCase" => {
                    let ch = char::from_u32(c.int(0) as u32).unwrap_or('\0');
                    let m = if n == "toLowerCase" { ch.to_lowercase().next() } else { ch.to_uppercase().next() };
                    m.unwrap_or(ch) as u64
                }
                "getNumericValue" | "digit" => {
                    let ch = char::from_u32(c.int(0) as u32).unwrap_or('\0');
                    let radix = if n == "digit" { c.int(1) as u32 } else { 36 };
                    ch.to_digit(radix).map(|d| d as i32).unwrap_or(-1) as u32 as u64
                }
                "logicalAnd" => (c.int(0) & c.int(1)) as u64,
                "logicalOr" => (c.int(0) | c.int(1)) as u64,
                "logicalXor" => (c.int(0) ^ c.int(1)) as u64,
                _ => return Ok(None),
            }
        }
        "Ljava/util/Arrays;" => match n {
            "toString" | "deepToString" => {
                let t = array_to_string(vm, c.obj(0))?;
                s(vm, &t)
            }
            "asList" => {
                let items = list_items(vm, c.obj(0));
                new_list(vm, "Ljava/util/ArrayList;", items) as u64
            }
            "fill" => {
                let arr = c.obj(0);
                let full = c.param_count() == 2;
                let vi = if full { 1 } else { 3 };
                let v = match c.param_char(vi) {
                    b'J' | b'D' => c.long(vi) as u64,
                    _ => c.int(vi) as u32 as u64,
                };
                if let Some(d) = vm.heap.array_mut(arr) {
                    let (a, b) = if full { (0, d.len()) } else { (c.int(1) as usize, (c.int(2) as usize).min(d.len())) };
                    for x in &mut d[a.min(b)..b] {
                        *x = v;
                    }
                }
                0
            }
            "sort" => {
                let arr = c.obj(0);
                let class = vm.heap.class_of(arr).unwrap_or_else(|| Rc::from("[I"));
                let mut data = vm.heap.array(arr).cloned().unwrap_or_default();
                let (lo, hi) = if c.param_count() >= 3 && c.param_char(1) == b'I' {
                    (c.int(1) as usize, (c.int(2) as usize).min(data.len()))
                } else {
                    (0, data.len())
                };
                let slice = &mut data[lo.min(hi)..hi];
                match &class[1..] {
                    "I" | "S" | "B" | "C" => slice.sort_by_key(|v| *v as u32 as i32),
                    "J" => slice.sort_by_key(|v| *v as i64),
                    "F" => slice.sort_by(|a, b| f32::from_bits(*a as u32).total_cmp(&f32::from_bits(*b as u32))),
                    "D" => slice.sort_by(|a, b| f64::from_bits(*a).total_cmp(&f64::from_bits(*b))),
                    _ => {
                        let cmp = if c.param_count() == 2 { c.obj(1) } else if c.param_count() == 4 { c.obj(3) } else { 0 };
                        let mut refs: Vec<u32> = slice.iter().map(|v| *v as u32).collect();
                        sort_refs(vm, &mut refs, cmp)?;
                        for (d, r) in slice.iter_mut().zip(refs) {
                            *d = r as u64;
                        }
                    }
                }
                if let Some(d) = vm.heap.array_mut(arr) {
                    *d = data;
                }
                0
            }
            "copyOf" | "copyOfRange" => {
                let arr = c.obj(0);
                let class = vm.heap.class_of(arr).unwrap_or_else(|| Rc::from("[Ljava/lang/Object;"));
                let data = vm.heap.array(arr).cloned().unwrap_or_default();
                let (a, b) = if n == "copyOf" { (0usize, c.int(1).max(0) as usize) } else { (c.int(1).max(0) as usize, c.int(2).max(0) as usize) };
                let out: Vec<u64> = (a..b).map(|i| data.get(i).copied().unwrap_or(0)).collect();
                vm.heap.alloc(class, Native::Array(out)) as u64
            }
            "equals" => {
                let (x, y) = (vm.heap.array(c.obj(0)).cloned(), vm.heap.array(c.obj(1)).cloned());
                (x == y) as u64
            }
            "hashCode" => {
                let data = vm.heap.array(c.obj(0)).cloned().unwrap_or_default();
                data.iter().fold(1i32, |h, v| h.wrapping_mul(31).wrapping_add(*v as u32 as i32)) as u32 as u64
            }
            "binarySearch" => {
                let data = vm.heap.array(c.obj(0)).cloned().unwrap_or_default();
                let key = c.int(1);
                match data.binary_search_by_key(&key, |v| *v as u32 as i32) {
                    Ok(i) => i as u64,
                    Err(i) => (-(i as i32) - 1) as u32 as u64,
                }
            }
            _ => return Ok(None),
        },
        "Ljava/util/Collections;" => match n {
            "sort" => {
                let l = c.obj(0);
                let mut items = list_items(vm, l);
                sort_refs(vm, &mut items, if c.param_count() > 1 { c.obj(1) } else { 0 })?;
                if let Some(o) = vm.heap.get_mut(l) {
                    o.native = Native::List(items);
                }
                0
            }
            "reverse" | "shuffle" => {
                let l = c.obj(0);
                let mut items = list_items(vm, l);
                if n == "reverse" {
                    items.reverse();
                } else {
                    for i in (1..items.len()).rev() {
                        let j = (global_random(vm) * (i + 1) as f64) as usize;
                        items.swap(i, j.min(i));
                    }
                }
                if let Some(o) = vm.heap.get_mut(l) {
                    o.native = Native::List(items);
                }
                0
            }
            "swap" => {
                if let Some(Native::List(items)) = vm.heap.get_mut(c.obj(0)).map(|o| &mut o.native) {
                    let (i, j) = (c.int(1) as usize, c.int(2) as usize);
                    if i < items.len() && j < items.len() {
                        items.swap(i, j);
                    }
                }
                0
            }
            "max" | "min" => {
                let items = collect_items(vm, c.obj(0))?;
                let cmp = if c.param_count() > 1 { c.obj(1) } else { 0 };
                let mut best: Option<u32> = None;
                for x in items {
                    best = Some(match best {
                        None => x,
                        Some(b) => {
                            let o = compare(vm, x, b, cmp)?;
                            if (n == "max" && o > 0) || (n == "min" && o < 0) { x } else { b }
                        }
                    });
                }
                match best {
                    Some(b) => b as u64,
                    None => return Err(vm.throw_new("Ljava/util/NoSuchElementException;", "")),
                }
            }
            "emptyList" => new_list(vm, "Ljava/util/ArrayList;", Vec::new()) as u64,
            "emptySet" => new_list(vm, "Ljava/util/LinkedHashSet;", Vec::new()) as u64,
            "emptyMap" => new_map(vm, "Ljava/util/LinkedHashMap;", Vec::new()) as u64,
            "singletonList" | "singleton" => {
                let cl = if n == "singleton" { "Ljava/util/LinkedHashSet;" } else { "Ljava/util/ArrayList;" };
                new_list(vm, cl, vec![c.obj(0)]) as u64
            }
            "singletonMap" => new_map(vm, "Ljava/util/LinkedHashMap;", vec![(c.obj(0), c.obj(1))]) as u64,
            "nCopies" => new_list(vm, "Ljava/util/ArrayList;", vec![c.obj(1); c.int(0).max(0) as usize]) as u64,
            "frequency" => {
                let items = collect_items(vm, c.obj(0))?;
                let mut k = 0;
                for x in items {
                    if fast_equals(vm, x, c.obj(1))? {
                        k += 1;
                    }
                }
                k as u64
            }
            "addAll" => {
                let l = c.obj(0);
                let more = list_items(vm, c.obj(1));
                if let Some(Native::List(items)) = vm.heap.get_mut(l).map(|o| &mut o.native) {
                    items.extend(more);
                }
                1
            }
            n2 if n2.starts_with("unmodifiable") || n2.starts_with("synchronized") => c.obj(0) as u64,
            _ => return Ok(None),
        },
        "Ljava/util/Objects;" => match n {
            "equals" => fast_equals(vm, c.obj(0), c.obj(1))? as u64,
            "hashCode" => vm.jhash(c.obj(0))? as u32 as u64,
            "hash" => {
                let items = list_items(vm, c.obj(0));
                let mut h: i32 = 1;
                for x in items {
                    h = h.wrapping_mul(31).wrapping_add(vm.jhash(x)?);
                }
                h as u32 as u64
            }
            "requireNonNull" => {
                if c.obj(0) == 0 {
                    let msg = if c.param_count() > 1 { vm.str_of(c.obj(1))? } else { String::new() };
                    return Err(vm.npe(&msg));
                }
                c.obj(0) as u64
            }
            "requireNonNullElse" => if c.obj(0) != 0 { c.obj(0) as u64 } else { c.obj(1) as u64 },
            "toString" => {
                if c.obj(0) == 0 && c.param_count() > 1 {
                    c.obj(1) as u64
                } else {
                    let t = vm.str_of(c.obj(0))?;
                    s(vm, &t)
                }
            }
            "isNull" => (c.obj(0) == 0) as u64,
            "nonNull" => (c.obj(0) != 0) as u64,
            "checkIndex" => c.int(0) as u32 as u64,
            _ => return Ok(None),
        },
        "Ljava/util/UUID;" if n == "randomUUID" => {
            let mut hex = String::new();
            for _ in 0..32 {
                let d = (global_random(vm) * 16.0) as u32;
                hex.push(std::char::from_digit(d.min(15), 16).unwrap_or('0'));
            }
            let t = format!("{}-{}-4{}-a{}-{}", &hex[0..8], &hex[8..12], &hex[13..16], &hex[17..20], &hex[20..32]);
            let o = vm.heap.new_obj("Ljava/util/UUID;");
            let sv = s(vm, &t);
            vm.heap.set_field(o, Rc::from("$s"), sv);
            o as u64
        }
        _ => return Ok(None),
    };
    Ok(Some(r))
}

fn radix_str(v: i64, radix: u32) -> String {
    if radix == 10 || !(2..=36).contains(&radix) {
        return v.to_string();
    }
    let neg = v < 0;
    let mut x = v.unsigned_abs();
    let mut digits = Vec::new();
    loop {
        digits.push(std::char::from_digit((x % radix as u64) as u32, radix).unwrap_or('0'));
        x /= radix as u64;
        if x == 0 {
            break;
        }
    }
    if neg {
        digits.push('-');
    }
    digits.iter().rev().collect()
}

fn resource_stream(vm: &mut Vm, class_desc: &str, path_obj: u32) -> u32 {
    let rel_owned = vm.str_of(path_obj).unwrap_or_default();
    let rel = rel_owned.trim_start_matches('/');
    if rel.is_empty() || rel.contains("..") {
        return 0;
    }
    let pkg = class_desc.trim_start_matches('L').trim_end_matches(';').rsplit_once('/').map(|(p, _)| p).unwrap_or("");
    let candidates = [rel.to_string(), format!("{pkg}/{rel}")];
    let data = candidates.iter().find_map(|path| vm.fw.read_file(path));
    let Some(data) = data else { return 0 };
    let cls = vm.heap.intern_class("Ljava/io/ByteArrayInputStream;");
    vm.heap.alloc(cls, Native::Stream { data: Rc::new(data), pos: 0 })
}

fn properties_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    match &*c.name {
        "load" => {
            let stream = c.obj(0);
            let bytes = match vm.heap.get(stream).map(|o| &o.native) {
                Some(Native::Stream { data, .. }) => data.as_ref().clone(),
                _ => Vec::new(),
            };
            let text = String::from_utf8_lossy(&bytes);
            let mut pairs = Vec::new();
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
                    continue;
                }
                let (k, v) = line.split_once('=').or_else(|| line.split_once(':')).unwrap_or((line, ""));
                let ks = s(vm, k.trim()) as u32;
                let vs = s(vm, v.trim()) as u32;
                pairs.push((ks, vs));
            }
            if let Some(o) = vm.heap.get_mut(this) {
                o.native = Native::Map(pairs);
            }
            Ok(Some(0))
        }
        "getProperty" => {
            let key = vm.str_of(c.obj(0)).unwrap_or_default();
            let fallback = if c.param_count() > 1 { c.obj(1) } else { 0 };
            let found = match vm.heap.get(this).map(|o| &o.native) {
                Some(Native::Map(pairs)) => pairs.iter().find(|(k, _)| vm.heap.str(*k).as_deref() == Some(key.as_str())).map(|(_, v)| *v),
                _ => None,
            };
            Ok(Some(found.unwrap_or(fallback) as u64))
        }
        "setProperty" => {
            let key = c.obj(0);
            let value = c.obj(1);
            let old = match vm.heap.get(this).map(|o| &o.native) {
                Some(Native::Map(pairs)) => {
                    let ks = vm.heap.str(key);
                    pairs.iter().find(|(k, _)| vm.heap.str(*k) == ks).map(|(_, v)| *v)
                }
                _ => None,
            };
            if let Some(o) = vm.heap.get_mut(this) {
                if let Native::Map(pairs) = &mut o.native {
                    pairs.push((key, value));
                } else {
                    o.native = Native::Map(vec![(key, value)]);
                }
            }
            Ok(Some(old.unwrap_or(0) as u64))
        }
        _ => Ok(None),
    }
}

fn generic_superclass_obj(vm: &mut Vm, name: &str) -> u64 {
    if name == "Ljava/lang/Object;" {
        return 0;
    }
    let sig = vm.classes.get(name).and_then(|cl| cl.signature.clone());
    if let Some(sig) = sig {
        if let Some(g) = dexfile::generic_superclass(&sig) {
            return reify_type(vm, &g) as u64;
        }
    }
    let sup = vm.classes.get(name).and_then(|cl| cl.super_name.clone());
    match sup {
        Some(s) => vm.class_object(&s) as u64,
        None => 0,
    }
}

fn reify_type(vm: &mut Vm, g: &GenType) -> u32 {
    match g {
        GenType::Raw(desc) => vm.class_object(desc),
        GenType::Var(name) => {
            let o = vm.heap.new_obj("Ljava/lang/reflect/TypeVariable;");
            let ns = s(vm, name);
            vm.heap.set_field(o, Rc::from("$name"), ns);
            o
        }
        GenType::Array(inner) => {
            let o = vm.heap.new_obj("Ljava/lang/reflect/GenericArrayType;");
            let comp = reify_type(vm, inner);
            vm.heap.set_field(o, Rc::from("$comp"), comp as u64);
            o
        }
        GenType::Param { raw, args } => {
            let o = vm.heap.new_obj("Ljava/lang/reflect/ParameterizedType;");
            let raw_c = vm.class_object(raw);
            vm.heap.set_field(o, Rc::from("$raw"), raw_c as u64);
            let items: Vec<u64> = args.iter().map(|a| reify_type(vm, a) as u64).collect();
            let arr = vm.heap.new_array("[Ljava/lang/reflect/Type;", items);
            vm.heap.set_field(o, Rc::from("$args"), arr as u64);
            o
        }
    }
}
