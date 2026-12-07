//! Native dispatch for framework methods: receiver-kind first, then java.*,
//! then android.*, then a lenient stub that records the unsupported API.

use std::rc::Rc;

use super::heap::Native;
use super::vm::{Flow, NativeCall, Vm, VmResult, pretty_class};
use super::{framework, jutil};

pub fn s(vm: &mut Vm, text: &str) -> u64 {
    vm.heap.new_str(text) as u64
}

pub fn opt_str(vm: &Vm, r: u32) -> Option<String> {
    if r == 0 { None } else { vm.heap.str(r).map(|s| s.to_string()) }
}

pub fn java_double(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if v == 0.0 {
        return if v.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    let a = v.abs();
    if (1e-3..1e7).contains(&a) {
        let s = format!("{v}");
        if s.contains('.') { s } else { s + ".0" }
    } else {
        sci(&format!("{v:e}"))
    }
}

pub fn java_float(v: f32) -> String {
    if v.is_nan() || v.is_infinite() || v == 0.0 {
        return java_double(v as f64);
    }
    let a = v.abs();
    if (1e-3..1e7).contains(&a) {
        let s = format!("{v}");
        if s.contains('.') { s } else { s + ".0" }
    } else {
        sci(&format!("{v:e}"))
    }
}

fn sci(s: &str) -> String {
    let (m, e) = s.split_once('e').unwrap_or((s, "0"));
    let m = if m.contains('.') { m.to_string() } else { format!("{m}.0") };
    format!("{m}E{e}")
}

pub fn java_hash(s: &str) -> i32 {
    s.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c as i32))
}

pub fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[derive(Clone, Copy, PartialEq)]
pub enum BoxKind {
    Int,
    Long,
    Float,
    Double,
    Bool,
    Char,
    Short,
    Byte,
}

pub fn box_kind(class: &str) -> Option<BoxKind> {
    Some(match class {
        "Ljava/lang/Integer;" => BoxKind::Int,
        "Ljava/lang/Long;" => BoxKind::Long,
        "Ljava/lang/Float;" => BoxKind::Float,
        "Ljava/lang/Double;" => BoxKind::Double,
        "Ljava/lang/Boolean;" => BoxKind::Bool,
        "Ljava/lang/Character;" => BoxKind::Char,
        "Ljava/lang/Short;" => BoxKind::Short,
        "Ljava/lang/Byte;" => BoxKind::Byte,
        _ => return None,
    })
}

pub fn box_class(k: BoxKind) -> &'static str {
    match k {
        BoxKind::Int => "Ljava/lang/Integer;",
        BoxKind::Long => "Ljava/lang/Long;",
        BoxKind::Float => "Ljava/lang/Float;",
        BoxKind::Double => "Ljava/lang/Double;",
        BoxKind::Bool => "Ljava/lang/Boolean;",
        BoxKind::Char => "Ljava/lang/Character;",
        BoxKind::Short => "Ljava/lang/Short;",
        BoxKind::Byte => "Ljava/lang/Byte;",
    }
}

pub fn new_box(vm: &mut Vm, k: BoxKind, v: u64) -> u32 {
    let small = match k {
        BoxKind::Int | BoxKind::Short | BoxKind::Byte => (-128..=127).contains(&(v as u32 as i32)),
        BoxKind::Long => (-128..=127).contains(&(v as i64)),
        BoxKind::Char => v < 128,
        BoxKind::Bool => true,
        BoxKind::Float | BoxKind::Double => false,
    };
    let key = (k as u8, v);
    if small {
        if let Some(&r) = vm.fw.box_cache.get(&key) {
            return r;
        }
    }
    let c = vm.heap.intern_class(box_class(k));
    let r = vm.heap.alloc(c, Native::Boxed(v));
    if small {
        vm.fw.box_cache.insert(key, r);
    }
    r
}

/// Unboxes any boxed primitive to (kind, raw).
pub fn unbox(vm: &Vm, r: u32) -> Option<(BoxKind, u64)> {
    let o = vm.heap.get(r)?;
    let k = box_kind(&o.class)?;
    match o.native {
        Native::Boxed(v) => Some((k, v)),
        _ => Some((k, 0)),
    }
}

pub fn box_f64(k: BoxKind, v: u64) -> f64 {
    match k {
        BoxKind::Long => v as i64 as f64,
        BoxKind::Float => f32::from_bits(v as u32) as f64,
        BoxKind::Double => f64::from_bits(v),
        _ => v as u32 as i32 as f64,
    }
}

pub fn box_i64(k: BoxKind, v: u64) -> i64 {
    match k {
        BoxKind::Long => v as i64,
        BoxKind::Float => f32::from_bits(v as u32) as i64,
        BoxKind::Double => f64::from_bits(v) as i64,
        BoxKind::Char => v as u16 as i64,
        _ => v as u32 as i32 as i64,
    }
}

pub fn box_to_string(k: BoxKind, v: u64) -> String {
    match k {
        BoxKind::Int | BoxKind::Short | BoxKind::Byte => (v as u32 as i32).to_string(),
        BoxKind::Long => (v as i64).to_string(),
        BoxKind::Float => java_float(f32::from_bits(v as u32)),
        BoxKind::Double => java_double(f64::from_bits(v)),
        BoxKind::Bool => (v != 0).to_string(),
        BoxKind::Char => char::from_u32(v as u32).map(String::from).unwrap_or_default(),
    }
}

pub fn invoke(vm: &mut Vm, c: &NativeCall) -> VmResult<u64> {
    if c.class.starts_with("Lorg/json/JSON") {
        if let Some(v) = super::json::call(vm, c)? {
            return Ok(v);
        }
    }
    if !c.is_static && &*c.name != "<init>" {
        let this = c.this();
        if this == 0 {
            return Err(vm.npe(&format!("Attempt to invoke {} on a null object reference", c.name)));
        }
        if let Some(v) = jutil::by_receiver(vm, c)? {
            return Ok(v);
        }
    }
    if let Some(v) = java_call(vm, c)? {
        return Ok(v);
    }
    if let Some(v) = jutil::java_util_call(vm, c)? {
        return Ok(v);
    }
    if let Some(v) = framework::call(vm, c)? {
        return Ok(v);
    }
    if !c.is_static {
        if let Some(v) = object_call(vm, c)? {
            return Ok(v);
        }
    }
    Ok(lenient(vm, c))
}

pub fn lenient(vm: &mut Vm, c: &NativeCall) -> u64 {
    if !vm.fw.compose_noted && c.class.contains("/compose/") {
        vm.fw.compose_noted = true;
        vm.fw.log('W', "nekodroid", "Jetpack Compose is not drawn; this screen stays blank unless the app also inflates a View");
    }
    if &*c.name != "<init>" {
        let sig = format!("{}.{}", pretty_class(&c.class), c.key);
        if vm.fw.unsupported.insert(sig.clone()) {
            vm.fw.log('W', "nekodroid", &format!("unsupported API stubbed: {sig}"));
        }
    }
    let ret = c.ret_type().to_string();
    match ret.as_bytes().first() {
        Some(b'L') => match ret.as_str() {
            "Ljava/lang/String;" | "Ljava/lang/CharSequence;" => s(vm, ""),
            "Ljava/util/List;" | "Ljava/util/Collection;" | "Ljava/lang/Iterable;" | "Ljava/util/ArrayList;" => {
                jutil::new_list(vm, "Ljava/util/ArrayList;", Vec::new()) as u64
            }
            "Ljava/util/Set;" => jutil::new_list(vm, "Ljava/util/LinkedHashSet;", Vec::new()) as u64,
            "Ljava/util/Map;" => jutil::new_map(vm, "Ljava/util/LinkedHashMap;", Vec::new()) as u64,
            r if r.starts_with("Ljava/lang/") || r == "Ljava/lang/Object;" => 0,
            r => vm.heap.new_obj(r) as u64,
        },
        Some(b'[') => {
            let c = vm.heap.intern_class(&ret);
            vm.heap.alloc(c, Native::Array(Vec::new())) as u64
        }
        _ => 0,
    }
}

fn object_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    Ok(Some(match &*c.key {
        "toString()Ljava/lang/String;" => {
            let class = vm.heap.class_of(this).unwrap_or_else(|| Rc::from("Ljava/lang/Object;"));
            if let Some(name) = vm.heap.str(vm.heap.field(this, "$name") as u32).filter(|_| vm.is_assignable(&class, "Ljava/lang/Enum;")) {
                let n = name.to_string();
                s(vm, &n)
            } else if vm.is_assignable(&class, "Ljava/lang/Throwable;") {
                let msg = opt_str(vm, vm.heap.field(this, "$msg") as u32);
                let t = match msg {
                    Some(m) => format!("{}: {m}", pretty_class(&class)),
                    None => pretty_class(&class),
                };
                s(vm, &t)
            } else {
                let t = format!("{}@{:x}", pretty_class(&class), this);
                s(vm, &t)
            }
        }
        "hashCode()I" => this as u64,
        "equals(Ljava/lang/Object;)Z" => (this == c.obj(0)) as u64,
        "getClass()Ljava/lang/Class;" => {
            let class = vm.heap.class_of(this).unwrap_or_else(|| Rc::from("Ljava/lang/Object;"));
            vm.class_object(&class) as u64
        }
        "clone()Ljava/lang/Object;" => {
            let Some(o) = vm.heap.get(this) else { return Ok(Some(0)) };
            let class = o.class.clone();
            let fields = o.fields.clone();
            let native = match &o.native {
                Native::Array(v) => Native::Array(v.clone()),
                Native::List(v) => Native::List(v.clone()),
                Native::Map(v) => Native::Map(v.clone()),
                _ => Native::None,
            };
            let r = vm.heap.alloc(class, native);
            if let Some(n) = vm.heap.get_mut(r) {
                n.fields = fields;
            }
            r as u64
        }
        "notify()V" | "notifyAll()V" | "wait()V" | "wait(J)V" | "finalize()V" => 0,
        _ => return Ok(None),
    }))
}

fn throwable_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    let set = |vm: &mut Vm, name: &str, v: u32| vm.heap.set_field(this, Rc::from(name), v as u64);
    Ok(Some(match &*c.key {
        "<init>()V" => 0,
        "<init>(Ljava/lang/String;)V" => {
            set(vm, "$msg", c.obj(0));
            0
        }
        "<init>(Ljava/lang/String;Ljava/lang/Throwable;)V" | "<init>(Ljava/lang/String;Ljava/lang/Throwable;ZZ)V" => {
            set(vm, "$msg", c.obj(0));
            set(vm, "$cause", c.obj(1));
            0
        }
        "<init>(Ljava/lang/Throwable;)V" => {
            let cause = c.obj(0);
            if cause != 0 {
                let m = vm.str_of(cause)?;
                let r = s(vm, &m) as u32;
                set(vm, "$msg", r);
            }
            set(vm, "$cause", cause);
            0
        }
        "getMessage()Ljava/lang/String;" | "getLocalizedMessage()Ljava/lang/String;" => vm.heap.field(this, "$msg"),
        "getCause()Ljava/lang/Throwable;" => vm.heap.field(this, "$cause"),
        "initCause(Ljava/lang/Throwable;)Ljava/lang/Throwable;" => {
            set(vm, "$cause", c.obj(0));
            this as u64
        }
        "fillInStackTrace()Ljava/lang/Throwable;" => this as u64,
        "printStackTrace()V" => {
            let t = vm.str_of(this)?;
            vm.fw.log('W', "System.err", &t);
            0
        }
        "getStackTrace()[Ljava/lang/StackTraceElement;" => vm.heap.new_array("[Ljava/lang/StackTraceElement;", Vec::new()) as u64,
        "setStackTrace([Ljava/lang/StackTraceElement;)V" | "addSuppressed(Ljava/lang/Throwable;)V" => 0,
        "getSuppressed()[Ljava/lang/Throwable;" => vm.heap.new_array("[Ljava/lang/Throwable;", Vec::new()) as u64,
        _ => return Ok(None),
    }))
}

fn java_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let class = c.class.clone();
    let key = &*c.key;
    if !c.is_static && vm.is_assignable(&class, "Ljava/lang/Throwable;") {
        if let Some(v) = throwable_call(vm, c)? {
            return Ok(Some(v));
        }
    }
    if !c.is_static && &*c.name == "<init>" {
        let this = c.this();
        match &*class {
            "Ljava/lang/Object;" => return Ok(Some(0)),
            "Ljava/lang/String;" => {
                let text = match key {
                    "<init>()V" => String::new(),
                    "<init>(Ljava/lang/String;)V" | "<init>(Ljava/lang/StringBuilder;)V" | "<init>(Ljava/lang/StringBuffer;)V" => {
                        vm.heap.str(c.obj(0)).map(|s| s.to_string()).unwrap_or_default()
                    }
                    "<init>([C)V" | "<init>([CII)V" => {
                        let arr = vm.heap.array(c.obj(0)).cloned().unwrap_or_default();
                        let (off, n) = if key == "<init>([CII)V" { (c.int(1) as usize, c.int(2) as usize) } else { (0, arr.len()) };
                        let units: Vec<u16> = arr.iter().skip(off).take(n).map(|v| *v as u16).collect();
                        String::from_utf16_lossy(&units)
                    }
                    "<init>([B)V" | "<init>([BLjava/lang/String;)V" | "<init>([BLjava/nio/charset/Charset;)V" | "<init>([BII)V" => {
                        let arr = vm.heap.array(c.obj(0)).cloned().unwrap_or_default();
                        let (off, n) = if key == "<init>([BII)V" { (c.int(1) as usize, c.int(2) as usize) } else { (0, arr.len()) };
                        let bytes: Vec<u8> = arr.iter().skip(off).take(n).map(|v| *v as u8).collect();
                        String::from_utf8_lossy(&bytes).into_owned()
                    }
                    _ => String::new(),
                };
                if let Some(o) = vm.heap.get_mut(this) {
                    o.native = Native::Str(Rc::from(text));
                }
                return Ok(Some(0));
            }
            "Ljava/lang/StringBuilder;" | "Ljava/lang/StringBuffer;" => {
                let init = match key {
                    "<init>(Ljava/lang/String;)V" | "<init>(Ljava/lang/CharSequence;)V" => vm.str_of(c.obj(0))?,
                    _ => String::new(),
                };
                if let Some(o) = vm.heap.get_mut(this) {
                    o.native = Native::Builder(init);
                }
                return Ok(Some(0));
            }
            "Ljava/lang/Enum;" => {
                vm.heap.set_field(this, Rc::from("$name"), c.obj(0) as u64);
                vm.heap.set_field(this, Rc::from("$ordinal"), c.int(1) as u32 as u64);
                return Ok(Some(0));
            }
            "Ljava/lang/Thread;" => {
                let r = if c.param_count() > 0 && c.param_types().first() == Some(&"Ljava/lang/Runnable;") { c.obj(0) } else { 0 };
                vm.heap.set_field(this, Rc::from("$r"), r as u64);
                return Ok(Some(0));
            }
            k if box_kind(k).is_some() => {
                let kind = box_kind(k).unwrap_or(BoxKind::Int);
                let v = match c.param_char(0) {
                    b'J' | b'D' => c.long(0) as u64,
                    b'L' => {
                        let t = vm.str_of(c.obj(0))?;
                        jutil::parse_box(vm, kind, &t)?
                    }
                    _ => c.int(0) as u32 as u64,
                };
                if let Some(o) = vm.heap.get_mut(this) {
                    o.native = Native::Boxed(v);
                }
                return Ok(Some(0));
            }
            _ => {}
        }
    }
    if !c.is_static && vm.is_assignable(&class, "Ljava/lang/Enum;") {
        let this = c.this();
        let r = match key {
            "name()Ljava/lang/String;" | "toString()Ljava/lang/String;" => Some(vm.heap.field(this, "$name")),
            "ordinal()I" | "hashCode()I" => Some(if key == "ordinal()I" { vm.heap.field(this, "$ordinal") } else { this as u64 }),
            "compareTo(Ljava/lang/Enum;)I" | "compareTo(Ljava/lang/Object;)I" => {
                let a = vm.heap.field(this, "$ordinal") as u32 as i32;
                let b = vm.heap.field(c.obj(0), "$ordinal") as u32 as i32;
                Some((a - b) as u32 as u64)
            }
            "getDeclaringClass()Ljava/lang/Class;" => {
                let cl = vm.heap.class_of(this).unwrap_or_else(|| Rc::from("Ljava/lang/Enum;"));
                Some(vm.class_object(&cl) as u64)
            }
            _ => None,
        };
        if r.is_some() {
            return Ok(r);
        }
    }
    if !c.is_static && &*class == "Ljava/lang/Thread;" {
        let this = c.this();
        match key {
            "start()V" => {
                vm.fw.post(this, 0.0, 0, "run()V");
                return Ok(Some(0));
            }
            "run()V" => {
                let r = vm.heap.field(this, "$r") as u32;
                if r != 0 {
                    vm.call_virtual(r, "run()V", &[])?;
                }
                return Ok(Some(0));
            }
            "join()V" | "join(J)V" | "interrupt()V" | "setDaemon(Z)V" | "setName(Ljava/lang/String;)V" | "setPriority(I)V" => return Ok(Some(0)),
            "isAlive()Z" | "isInterrupted()Z" => return Ok(Some(0)),
            "getName()Ljava/lang/String;" => return Ok(Some(s(vm, "main"))),
            _ => {}
        }
    }
    if !c.is_static && &*class == "Ljava/lang/Class;" {
        let this = c.this();
        let raw = match vm.heap.get(this).map(|o| &o.native) {
            Some(Native::Class(n)) => n.clone(),
            _ => Rc::from("Ljava/lang/Object;"),
        };
        let dotted = pretty_class(&raw);
        return Ok(Some(match &*c.name {
            "getName" | "getCanonicalName" | "getTypeName" => s(vm, &dotted),
            "getSimpleName" => s(vm, dotted.rsplit('.').next().unwrap_or(&dotted)),
            "newInstance" => class_new(vm, &raw)?,
            "asSubclass" => this as u64,
            "cast" => c.obj(0) as u64,
            "getAnnotation" | "getDeclaredAnnotation" => 0,
            "isAnnotationPresent" => 0,
            "getPackage" => {
                let pkg = dotted.rsplit_once('.').map(|(p, _)| p).unwrap_or("");
                let o = vm.heap.new_obj("Ljava/lang/Package;");
                let ps = s(vm, pkg);
                vm.heap.set_field(o, Rc::from("$name"), ps);
                o as u64
            }
            "desiredAssertionStatus" | "isArray" | "isPrimitive" | "isInterface" | "isEnum" | "isAnnotation" => 0,
            _ => return Ok(None),
        }));
    }
    if !c.is_static && &*class == "Ljava/lang/Package;" && &*c.name == "getName" {
        return Ok(Some(vm.heap.field(c.this(), "$name")));
    }
    if c.is_static {
        if let Some(v) = java_static(vm, c)? {
            return Ok(Some(v));
        }
    }
    Ok(None)
}

fn class_new(vm: &mut Vm, desc: &str) -> VmResult<u64> {
    if vm.is_app_class(desc) {
        Ok(vm.construct(desc, "<init>()V", &[])? as u64)
    } else {
        Ok(vm.heap.new_obj(desc) as u64)
    }
}

fn java_static(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let key = &*c.key;
    let name = &*c.name;
    Ok(Some(match &*c.class {
        "Ljava/lang/Math;" | "Ljava/lang/StrictMath;" => {
            let p = c.param_char(0);
            let d0 = || if p == b'F' { c.float(0) as f64 } else { c.double(0) };
            let d1 = || if p == b'F' { c.float(1) as f64 } else { c.double(1) };
            let ret_f = |v: f64| -> u64 {
                match c.ret_type() {
                    "F" => (v as f32).to_bits() as u64,
                    _ => v.to_bits(),
                }
            };
            match (name, p) {
                ("abs", b'I') => c.int(0).wrapping_abs() as u32 as u64,
                ("abs", b'J') => c.long(0).wrapping_abs() as u64,
                ("abs", _) => ret_f(d0().abs()),
                ("max", b'I') => c.int(0).max(c.int(1)) as u32 as u64,
                ("min", b'I') => c.int(0).min(c.int(1)) as u32 as u64,
                ("max", b'J') => c.long(0).max(c.long(1)) as u64,
                ("min", b'J') => c.long(0).min(c.long(1)) as u64,
                ("max", _) => ret_f(d0().max(d1())),
                ("min", _) => ret_f(d0().min(d1())),
                ("floorDiv", b'I') => c.int(0).div_euclid(c.int(1).max(1)) as u32 as u64,
                ("floorMod", b'I') => {
                    let (x, y) = (c.int(0), c.int(1));
                    if y == 0 {
                        return Err(vm.throw_new("Ljava/lang/ArithmeticException;", "/ by zero"));
                    }
                    (((x % y) + y) % y) as u32 as u64
                }
                ("floorMod", b'J') => {
                    let (x, y) = (c.long(0), c.long(1));
                    if y == 0 {
                        return Err(vm.throw_new("Ljava/lang/ArithmeticException;", "/ by zero"));
                    }
                    (((x % y) + y) % y) as u64
                }
                ("round", b'F') => ((c.float(0) as f64 + 0.5).floor() as i32) as u32 as u64,
                ("round", _) => ((c.double(0) + 0.5).floor() as i64) as u64,
                ("random", _) => {
                    let r = jutil::global_random(vm);
                    r.to_bits()
                }
                ("addExact", b'I') => c.int(0).wrapping_add(c.int(1)) as u32 as u64,
                ("multiplyExact", b'I') => c.int(0).wrapping_mul(c.int(1)) as u32 as u64,
                ("toIntExact", _) => c.long(0) as i32 as u32 as u64,
                _ => {
                    let x = d0();
                    let v = match name {
                        "sqrt" => x.sqrt(),
                        "cbrt" => x.cbrt(),
                        "pow" => x.powf(d1()),
                        "exp" => x.exp(),
                        "log" => x.ln(),
                        "log10" => x.log10(),
                        "log1p" => x.ln_1p(),
                        "sin" => x.sin(),
                        "cos" => x.cos(),
                        "tan" => x.tan(),
                        "asin" => x.asin(),
                        "acos" => x.acos(),
                        "atan" => x.atan(),
                        "atan2" => x.atan2(d1()),
                        "sinh" => x.sinh(),
                        "cosh" => x.cosh(),
                        "tanh" => x.tanh(),
                        "hypot" => x.hypot(d1()),
                        "floor" => x.floor(),
                        "ceil" => x.ceil(),
                        "rint" => {
                            let r = x.round();
                            if (x - x.trunc()).abs() == 0.5 { 2.0 * (x / 2.0).round() } else { r }
                        }
                        "signum" => {
                            if x == 0.0 || x.is_nan() { x } else { x.signum() }
                        }
                        "toRadians" => x.to_radians(),
                        "toDegrees" => x.to_degrees(),
                        _ => return Ok(None),
                    };
                    ret_f(v)
                }
            }
        }
        "Ljava/lang/System;" => match name {
            "currentTimeMillis" => vm.fw.wall_ms as i64 as u64,
            "nanoTime" => (vm.fw.now_ms * 1_000_000.0) as i64 as u64,
            "arraycopy" => {
                let (src, sp, dst, dp, n) = (c.obj(0), c.int(1), c.obj(2), c.int(3), c.int(4));
                if src == 0 || dst == 0 {
                    return Err(vm.npe("arraycopy null"));
                }
                let slen = vm.heap.array(src).map(|a| a.len()).unwrap_or(0) as i64;
                let dlen = vm.heap.array(dst).map(|a| a.len()).unwrap_or(0) as i64;
                if sp < 0 || dp < 0 || n < 0 || sp as i64 + n as i64 > slen || dp as i64 + n as i64 > dlen {
                    return Err(vm.throw_new("Ljava/lang/ArrayIndexOutOfBoundsException;", "arraycopy out of bounds"));
                }
                let tmp: Vec<u64> = vm.heap.array(src).map(|a| a[sp as usize..(sp + n) as usize].to_vec()).unwrap_or_default();
                if let Some(d) = vm.heap.array_mut(dst) {
                    d[dp as usize..(dp + n) as usize].copy_from_slice(&tmp);
                }
                0
            }
            "identityHashCode" => c.obj(0) as u64,
            "lineSeparator" => s(vm, "\n"),
            "getProperty" | "getenv" => {
                if c.param_count() > 1 { c.obj(1) as u64 } else { 0 }
            }
            "exit" => {
                vm.fw.exit_requested = true;
                0
            }
            "gc" | "runFinalization" | "loadLibrary" | "load" => 0,
            _ => return Ok(None),
        },
        "Ljava/lang/Thread;" => match name {
            "sleep" => 0,
            "currentThread" => {
                if vm.fw.main_thread == 0 {
                    vm.fw.main_thread = vm.heap.new_obj("Ljava/lang/Thread;");
                }
                vm.fw.main_thread as u64
            }
            "yield" | "interrupted" => 0,
            _ => return Ok(None),
        },
        "Ljava/lang/Class;" if name == "forName" => {
            let n = vm.str_of(c.obj(0))?;
            let desc = if n.starts_with('L') && n.ends_with(';') { n } else { format!("L{};", n.replace('.', "/")) };
            vm.class_object(&desc) as u64
        }
        "Ljava/lang/Enum;" if name == "valueOf" => {
            let cls = match vm.heap.get(c.obj(0)).map(|o| &o.native) {
                Some(Native::Class(n)) => n.clone(),
                _ => return Ok(Some(0)),
            };
            let want = vm.str_of(c.obj(1))?;
            let values_key = format!("values()[{cls}");
            let arr = vm.call_static(&cls, &values_key, &[])? as u32;
            let items = vm.heap.array(arr).cloned().unwrap_or_default();
            for it in items {
                let n = opt_str(vm, vm.heap.field(it as u32, "$name") as u32);
                if n.as_deref() == Some(want.as_str()) {
                    return Ok(Some(it));
                }
            }
            return Err(vm.throw_new("Ljava/lang/IllegalArgumentException;", &format!("No enum constant {}.{want}", pretty_class(&cls))));
        }
        _ => {
            let _ = key;
            return Ok(None);
        }
    }))
}

pub fn get_static(vm: &mut Vm, class: &str, name: &str, ty: &str) -> VmResult<u64> {
    let full: Rc<str> = Rc::from(format!("{class}->{name}"));
    if let Some(v) = vm.statics.get(&full) {
        return Ok(*v);
    }
    let v = match (class, name) {
        ("Ljava/lang/System;", "out") | ("Ljava/lang/System;", "err") => {
            let o = vm.heap.new_obj("Ljava/io/PrintStream;");
            vm.heap.set_field(o, Rc::from("$err"), (name == "err") as u64);
            o as u64
        }
        ("Ljava/lang/Boolean;", "TRUE") => new_box(vm, BoxKind::Bool, 1) as u64,
        ("Ljava/lang/Boolean;", "FALSE") => new_box(vm, BoxKind::Bool, 0) as u64,
        ("Ljava/lang/Integer;", "MAX_VALUE") => i32::MAX as u32 as u64,
        ("Ljava/lang/Integer;", "MIN_VALUE") => i32::MIN as u32 as u64,
        ("Ljava/lang/Long;", "MAX_VALUE") => i64::MAX as u64,
        ("Ljava/lang/Long;", "MIN_VALUE") => i64::MIN as u64,
        ("Ljava/lang/Integer;", "TYPE") => vm.class_object("I") as u64,
        ("Ljava/lang/Math;", "PI") | ("Ljava/lang/StrictMath;", "PI") => std::f64::consts::PI.to_bits(),
        ("Ljava/lang/Math;", "E") | ("Ljava/lang/StrictMath;", "E") => std::f64::consts::E.to_bits(),
        _ => {
            if let Some(v) = framework::get_static(vm, class, name)? {
                v
            } else if ty.starts_with('L') && !ty.starts_with("Ljava/lang/") {
                vm.heap.new_obj(ty) as u64
            } else {
                0
            }
        }
    };
    vm.statics.insert(full, v);
    Ok(v)
}

pub fn fatal_from(vm: &mut Vm, f: Flow) -> String {
    match f {
        Flow::Fatal(m) => m,
        Flow::Throw(ex) => {
            let text = vm.str_of(ex).unwrap_or_else(|_| "exception".into());
            let mut out = text;
            for line in &vm.trace {
                out.push_str("\n    at ");
                out.push_str(line);
            }
            out
        }
    }
}
