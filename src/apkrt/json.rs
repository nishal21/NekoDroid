//! org.json, enough for apps that build a config object and read it back.
//! `put` returns the same object. A missing `get*` throws JSONException.

use super::heap::Native;
use super::native::{self, BoxKind, new_box, s};
use super::vm::{NativeCall, Vm, VmResult};

pub fn call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let class = &*c.class;
    let array = class.ends_with("JSONArray;");
    let object = class.ends_with("JSONObject;");
    if !array && !object {
        return Ok(None);
    }
    let this = c.this();
    let n = &*c.name;
    if n == "<init>" {
        if c.param_count() > 0 && c.param_char(0) == b'L' && c.param_types().first() == Some(&"Ljava/lang/String;") {
            let text = vm.str_of(c.obj(0))?;
            let built = parse_json(vm, &text)?;
            move_json(vm, built, this, array);
        } else if array {
            set_list(vm, this, Vec::new());
        } else {
            set_map(vm, this, Vec::new());
        }
        return Ok(Some(0));
    }
    if array {
        return array_call(vm, c);
    }
    Ok(Some(match n {
        "put" => {
            let key = c.obj(0);
            let val = json_val(vm, c, 1)?;
            let mut pairs = map_pairs(vm, this);
            if let Some(i) = find_key(vm, &pairs, key)? {
                pairs[i].1 = val;
            } else {
                pairs.push((key, val));
            }
            set_map(vm, this, pairs);
            this as u64
        }
        "has" => find_key(vm, &map_pairs(vm, this), c.obj(0))?.is_some() as u64,
        "length" => map_pairs(vm, this).len() as u64,
        "keys" => {
            let items: Vec<u32> = map_pairs(vm, this).iter().map(|(k, _)| *k).collect();
            let cl = vm.heap.intern_class("Ljava/util/Iterator;");
            vm.heap.alloc(cl, Native::Iter { items, pos: 0, src: this }) as u64
        }
        "get" | "getString" | "getBoolean" | "getInt" | "getLong" | "getDouble" | "getJSONObject" | "getJSONArray" => {
            let key = vm.str_of(c.obj(0))?;
            match lookup(vm, this, c.obj(0))? {
                Some(v) => json_coerce(vm, n, v)?,
                None => return Err(vm.throw_new("Lorg/json/JSONException;", &format!("No value for {key}"))),
            }
        }
        "opt" | "optString" | "optBoolean" | "optInt" | "optLong" | "optDouble" | "optJSONObject" | "optJSONArray" => {
            match lookup(vm, this, c.obj(0))? {
                Some(v) => json_coerce(vm, n.trim_start_matches("opt"), v)?,
                None if n == "optString" && c.param_count() > 1 => c.obj(1) as u64,
                None if n == "optString" => s(vm, ""),
                None if n == "optBoolean" => 0,
                None if n == "optInt" || n == "optLong" => {
                    if c.param_count() > 1 { c.int(1) as u32 as u64 } else { 0 }
                }
                None => 0,
            }
        }
        "remove" => {
            let key = c.obj(0);
            let mut pairs = map_pairs(vm, this);
            let old = match find_key(vm, &pairs, key)? {
                Some(i) => pairs.remove(i).1,
                None => 0,
            };
            set_map(vm, this, pairs);
            old as u64
        }
        "toString" => {
            let t = dump_object(vm, this)?;
            s(vm, &t)
        }
        _ => return Ok(None),
    }))
}

fn array_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    let n = &*c.name;
    let mut items = list_items(vm, this);
    Ok(Some(match n {
        "put" => {
            let val = if c.param_char(0) == b'I' && c.param_count() > 1 {
                let idx = c.int(0) as usize;
                let val = json_val(vm, c, 1)?;
                if idx < items.len() {
                    items[idx] = val;
                }
                val
            } else {
                let val = json_val(vm, c, 0)?;
                items.push(val);
                val
            };
            let _ = val;
            set_list(vm, this, items);
            this as u64
        }
        "length" => items.len() as u64,
        "get" | "getString" | "getBoolean" | "getInt" | "getJSONObject" | "getJSONArray" => {
            let i = c.int(0);
            match items.get(i as usize).copied() {
                Some(v) => json_coerce(vm, n, v)?,
                None => return Err(vm.throw_new("Lorg/json/JSONException;", &format!("Index {i} out of range"))),
            }
        }
        "optString" => items.get(c.int(0) as usize).copied().map(|v| json_coerce(vm, "getString", v)).transpose()?.unwrap_or_else(|| s(vm, "")),
        "toString" => {
            let t = dump_array(vm, this)?;
            s(vm, &t)
        }
        _ => return Ok(None),
    }))
}

fn json_val(vm: &mut Vm, c: &NativeCall, i: usize) -> VmResult<u32> {
    Ok(match c.param_char(i) {
        b'Z' => new_box(vm, BoxKind::Bool, c.int(i) as u32 as u64),
        b'I' => new_box(vm, BoxKind::Int, c.int(i) as u32 as u64),
        b'J' => new_box(vm, BoxKind::Long, c.long(i) as u64),
        b'F' => new_box(vm, BoxKind::Float, c.float(i).to_bits() as u64),
        b'D' => new_box(vm, BoxKind::Double, c.double(i).to_bits()),
        b'L' => c.obj(i),
        _ => 0,
    })
}

fn json_coerce(vm: &mut Vm, op: &str, v: u32) -> VmResult<u64> {
    let as_string = || -> VmResult<String> {
        if let Some(t) = vm.heap.str(v) {
            return Ok(t.to_string());
        }
        if let Some((k, bits)) = native::unbox(vm, v) {
            return Ok(native::box_to_string(k, bits));
        }
        Ok(String::new())
    };
    Ok(match op {
        "get" | "getJSONObject" | "getJSONArray" | "JSONObject" | "JSONArray" => v as u64,
        "getString" | "String" => s(vm, &as_string()?),
        "getBoolean" | "Boolean" => {
            if let Some((BoxKind::Bool, b)) = native::unbox(vm, v) {
                (b != 0) as u64
            } else {
                let t = as_string()?;
                (t == "true" || t == "1") as u64
            }
        }
        "getInt" | "Int" => {
            if let Some((k, bits)) = native::unbox(vm, v) {
                native::box_i64(k, bits) as i32 as u32 as u64
            } else {
                as_string()?.parse::<i32>().unwrap_or(0) as u32 as u64
            }
        }
        "getLong" | "Long" => {
            if let Some((k, bits)) = native::unbox(vm, v) {
                native::box_i64(k, bits) as u64
            } else {
                as_string()?.parse::<i64>().unwrap_or(0) as u64
            }
        }
        "getDouble" | "Double" => {
            if let Some((k, bits)) = native::unbox(vm, v) {
                native::box_f64(k, bits).to_bits()
            } else {
                as_string()?.parse::<f64>().unwrap_or(0.0).to_bits()
            }
        }
        _ => v as u64,
    })
}

fn map_pairs(vm: &Vm, this: u32) -> Vec<(u32, u32)> {
    match vm.heap.get(this).map(|o| &o.native) {
        Some(Native::Map(m)) => m.clone(),
        _ => Vec::new(),
    }
}

fn list_items(vm: &Vm, this: u32) -> Vec<u32> {
    match vm.heap.get(this).map(|o| &o.native) {
        Some(Native::List(v)) => v.clone(),
        _ => Vec::new(),
    }
}

fn set_map(vm: &mut Vm, this: u32, pairs: Vec<(u32, u32)>) {
    if let Some(o) = vm.heap.get_mut(this) {
        o.native = Native::Map(pairs);
    }
}

fn set_list(vm: &mut Vm, this: u32, items: Vec<u32>) {
    if let Some(o) = vm.heap.get_mut(this) {
        o.native = Native::List(items);
    }
}

fn find_key(vm: &mut Vm, pairs: &[(u32, u32)], key: u32) -> VmResult<Option<usize>> {
    for (i, (k, _)) in pairs.iter().enumerate() {
        if vm.str_of(*k)? == vm.str_of(key)? {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

fn lookup(vm: &mut Vm, this: u32, key: u32) -> VmResult<Option<u32>> {
    let pairs = map_pairs(vm, this);
    Ok(find_key(vm, &pairs, key)?.map(|i| pairs[i].1))
}

fn move_json(vm: &mut Vm, built: u32, this: u32, array: bool) {
    if array {
        set_list(vm, this, list_items(vm, built));
    } else {
        set_map(vm, this, map_pairs(vm, built));
    }
}

fn dump_object(vm: &mut Vm, this: u32) -> VmResult<String> {
    let mut out = String::from("{");
    for (i, (k, v)) in map_pairs(vm, this).iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(&vm.str_of(*k)?);
        out.push_str("\":");
        out.push_str(&dump_value(vm, *v)?);
    }
    out.push('}');
    Ok(out)
}

fn dump_array(vm: &mut Vm, this: u32) -> VmResult<String> {
    let mut out = String::from("[");
    for (i, v) in list_items(vm, this).iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&dump_value(vm, *v)?);
    }
    out.push(']');
    Ok(out)
}

fn dump_value(vm: &mut Vm, v: u32) -> VmResult<String> {
    if v == 0 {
        return Ok("null".into());
    }
    let class = vm.heap.class_of(v).unwrap_or_else(|| std::rc::Rc::from(""));
    if class.ends_with("JSONObject;") {
        return dump_object(vm, v);
    }
    if class.ends_with("JSONArray;") {
        return dump_array(vm, v);
    }
    if let Some(t) = vm.heap.str(v) {
        return Ok(format!("\"{t}\""));
    }
    if let Some((k, bits)) = native::unbox(vm, v) {
        return Ok(native::box_to_string(k, bits));
    }
    Ok("null".into())
}

struct Parse<'a> {
    s: &'a [u8],
    i: usize,
}

fn parse_json(vm: &mut Vm, text: &str) -> VmResult<u32> {
    let mut p = Parse { s: text.as_bytes(), i: 0 };
    parse_value(vm, &mut p)
}

fn parse_value(vm: &mut Vm, p: &mut Parse<'_>) -> VmResult<u32> {
    p.skip();
    let b = p.bump().ok_or_else(|| vm.throw_new("Lorg/json/JSONException;", "empty json"))?;
    match b {
        b'{' => parse_object(vm, p),
        b'[' => parse_array(vm, p),
        b'"' => Ok(vm.heap.new_str(&p.string())),
        b't' => {
            p.eat(b"rue");
            Ok(new_box(vm, BoxKind::Bool, 1))
        }
        b'f' => {
            p.eat(b"alse");
            Ok(new_box(vm, BoxKind::Bool, 0))
        }
        b'n' => {
            p.eat(b"ull");
            Ok(0)
        }
        b'-' | b'0'..=b'9' => {
            p.i -= 1;
            let n = p.number();
            if n.contains('.') || n.contains('e') || n.contains('E') {
                Ok(new_box(vm, BoxKind::Double, n.parse::<f64>().unwrap_or(0.0).to_bits()))
            } else if let Ok(i) = n.parse::<i32>() {
                Ok(new_box(vm, BoxKind::Int, i as u32 as u64))
            } else {
                Ok(new_box(vm, BoxKind::Long, n.parse::<i64>().unwrap_or(0) as u64))
            }
        }
        _ => Err(vm.throw_new("Lorg/json/JSONException;", "bad json")),
    }
}

fn parse_object(vm: &mut Vm, p: &mut Parse<'_>) -> VmResult<u32> {
    let obj = vm.heap.new_obj("Lorg/json/JSONObject;");
    let mut pairs = Vec::new();
    p.skip();
    if p.peek() == Some(b'}') {
        p.i += 1;
        set_map(vm, obj, pairs);
        return Ok(obj);
    }
    loop {
        p.skip();
        if p.bump() != Some(b'"') {
            return Err(vm.throw_new("Lorg/json/JSONException;", "expected key"));
        }
        let key = vm.heap.new_str(&p.string());
        p.skip();
        if p.bump() != Some(b':') {
            return Err(vm.throw_new("Lorg/json/JSONException;", "expected colon"));
        }
        let val = parse_value(vm, p)?;
        pairs.push((key, val));
        p.skip();
        match p.bump() {
            Some(b',') => continue,
            Some(b'}') => break,
            _ => return Err(vm.throw_new("Lorg/json/JSONException;", "expected }")),
        }
    }
    set_map(vm, obj, pairs);
    Ok(obj)
}

fn parse_array(vm: &mut Vm, p: &mut Parse<'_>) -> VmResult<u32> {
    let arr = vm.heap.new_obj("Lorg/json/JSONArray;");
    let mut items = Vec::new();
    p.skip();
    if p.peek() == Some(b']') {
        p.i += 1;
        set_list(vm, arr, items);
        return Ok(arr);
    }
    loop {
        items.push(parse_value(vm, p)?);
        p.skip();
        match p.bump() {
            Some(b',') => continue,
            Some(b']') => break,
            _ => return Err(vm.throw_new("Lorg/json/JSONException;", "expected ]")),
        }
    }
    set_list(vm, arr, items);
    Ok(arr)
}

impl Parse<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.i += 1;
        Some(b)
    }
    fn eat(&mut self, rest: &[u8]) {
        if self.s.get(self.i..).is_some_and(|s| s.starts_with(rest)) {
            self.i += rest.len();
        }
    }
    fn string(&mut self) -> String {
        let mut out = String::new();
        while let Some(b) = self.bump() {
            match b {
                b'"' => break,
                b'\\' => match self.bump() {
                    Some(b'n') => out.push('\n'),
                    Some(b't') => out.push('\t'),
                    Some(b'r') => out.push('\r'),
                    Some(b'u') => {
                        let hex = self.s.get(self.i..self.i + 4).and_then(|h| std::str::from_utf8(h).ok()).unwrap_or("0");
                        self.i += 4;
                        if let Some(ch) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
                            out.push(ch);
                        }
                    }
                    Some(other) => out.push(other as char),
                    None => break,
                },
                _ => out.push(b as char),
            }
        }
        out
    }
    fn number(&mut self) -> String {
        let start = self.i;
        while self.i < self.s.len() && matches!(self.s[self.i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
            self.i += 1;
        }
        String::from_utf8_lossy(&self.s[start..self.i]).into_owned()
    }
}
