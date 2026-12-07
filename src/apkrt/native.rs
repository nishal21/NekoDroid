//! Native dispatch for framework methods: receiver-kind first, then java.*,
//! then android.*, then a lenient stub that records the unsupported API.

use std::rc::Rc;

use super::heap::Native;
use super::vm::{Flow, NativeCall, Vm, VmResult, pretty_class};
use super::{framework, jutil};

pub fn s(vm: &mut Vm, text: &str) -> u64 {
    vm.heap.new_str(text) as u64
}

/// Kotlin's null check reads frame 0. An empty trace throws before the real error.
fn stack_elements(vm: &mut Vm) -> u32 {
    let class_name = s(vm, "android.app.Activity");
    let method_name = s(vm, "onCreate");
    let el = vm.heap.new_obj("Ljava/lang/StackTraceElement;");
    vm.heap.set_field(el, Rc::from("declaringClass"), class_name);
    vm.heap.set_field(el, Rc::from("methodName"), method_name);
    vm.heap.new_array("[Ljava/lang/StackTraceElement;", vec![el as u64])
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

pub fn dispatch(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    if c.class.starts_with("Lorg/json/JSON") {
        if let Some(v) = super::json::call(vm, c)? {
            return Ok(Some(v));
        }
    }
    if let Some(v) = kotlin_reflect(vm, c)? {
        return Ok(Some(v));
    }
    if !c.is_static && &*c.name != "<init>" {
        let this = c.this();
        if this == 0 {
            if c.name.as_ref() == "install" && c.class.contains("splashscreen/") {
                return Ok(Some(0));
            }
            return Err(vm.npe(&format!("Attempt to invoke {} on a null object reference", c.name)));
        }
        if let Some(v) = jutil::by_receiver(vm, c)? {
            return Ok(Some(v));
        }
    }
    if let Some(v) = java_call(vm, c)? {
        return Ok(Some(v));
    }
    if let Some(v) = jutil::java_util_call(vm, c)? {
        return Ok(Some(v));
    }
    if let Some(v) = framework::call(vm, c)? {
        return Ok(Some(v));
    }
    if !c.is_static {
        if let Some(v) = object_call(vm, c)? {
            return Ok(Some(v));
        }
    }
    if let Some(v) = super::compose::call(vm, c)? {
        return Ok(Some(v));
    }
    Ok(None)
}

fn kotlin_reflect(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let name = c.name.as_ref();
    if name == "getOrCreateKotlinClass" {
        let cls = c.obj(0);
        let dotted = match vm.heap.get(cls).map(|o| &o.native) {
            Some(Native::Class(n)) => pretty_class(n),
            _ => pretty_class(&vm.heap.class_of(cls).unwrap_or_else(|| Rc::from("Ljava/lang/Object;"))),
        };
        let o = vm.heap.new_obj("Lkotlin/jvm/internal/ClassReference;");
        let qn = s(vm, &dotted);
        vm.heap.set_field(o, Rc::from("$qn"), qn);
        vm.heap.set_field(o, Rc::from("$jclass"), cls as u64);
        return Ok(Some(o as u64));
    }
    if name == "getQualifiedName" && (c.class.contains("KClass") || c.class.contains("ClassReference")) {
        let qn = vm.heap.field(c.this(), "$qn");
        if qn != 0 {
            return Ok(Some(qn));
        }
        let dotted = pretty_class(&vm.heap.class_of(c.this()).unwrap_or_else(|| Rc::from("Ljava/lang/Object;")));
        return Ok(Some(s(vm, &dotted)));
    }
    if name == "classFqNameOf" {
        let raw = opt_str(vm, c.obj(0)).unwrap_or_default();
        let dotted = if raw.starts_with('L') && raw.ends_with(';') { pretty_class(&raw) } else { raw };
        return Ok(Some(s(vm, &dotted)));
    }
    Ok(None)
}

pub fn invoke(vm: &mut Vm, c: &NativeCall) -> VmResult<u64> {
    if let Some(v) = dispatch(vm, c)? {
        return Ok(v);
    }
    Ok(lenient(vm, c))
}

pub fn lenient(vm: &mut Vm, c: &NativeCall) -> u64 {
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
        "getStackTrace()[Ljava/lang/StackTraceElement;" => stack_elements(vm) as u64,
        "setStackTrace([Ljava/lang/StackTraceElement;)V" | "addSuppressed(Ljava/lang/Throwable;)V" => 0,
        "getSuppressed()[Ljava/lang/Throwable;" => vm.heap.new_array("[Ljava/lang/Throwable;", Vec::new()) as u64,
        _ => return Ok(None),
    }))
}

fn unsafe_singleton(vm: &mut Vm) -> u64 {
    let key: Rc<str> = Rc::from("Lsun/misc/Unsafe;->theUnsafe");
    if let Some(v) = vm.statics.get(&key).copied() {
        return v;
    }
    let o = vm.heap.new_obj("Lsun/misc/Unsafe;") as u64;
    vm.statics.insert(key, o);
    o
}

fn java_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let class = c.class.clone();
    let key = &*c.key;
    if class.ends_with("reflect/Field;") && !c.is_static {
        return Ok(Some(match &*c.name {
            "setAccessible" | "set" | "setInt" | "setLong" | "setBoolean" => 0,
            "get" | "getInt" | "getLong" | "getBoolean" => {
                let fname = vm.str_of(vm.heap.field(c.this(), "$name") as u32).unwrap_or_default();
                if fname.to_ascii_lowercase().contains("unsafe") || fname == "THE_ONE" {
                    unsafe_singleton(vm)
                } else {
                    0
                }
            }
            _ => return Ok(None),
        }));
    }
    if class.ends_with("concurrent/TimeUnit;") && !c.is_static {
        let dst = vm.heap.field(c.this(), "$scale") as i64;
        let dst = if dst == 0 { 1 } else { dst };
        return Ok(Some(match &*c.name {
            "convert" => {
                let src = vm.heap.field(c.obj(1), "$scale") as i64;
                let src = if src == 0 { 1 } else { src };
                convert_unit(c.long(0), src, dst) as u64
            }
            "toNanos" => convert_unit(c.long(0), dst, 1) as u64,
            "toMicros" => convert_unit(c.long(0), dst, 1_000) as u64,
            "toMillis" => convert_unit(c.long(0), dst, 1_000_000) as u64,
            "toSeconds" => convert_unit(c.long(0), dst, 1_000_000_000) as u64,
            "toMinutes" => convert_unit(c.long(0), dst, 60_000_000_000) as u64,
            "toHours" => convert_unit(c.long(0), dst, 3_600_000_000_000) as u64,
            "toDays" => convert_unit(c.long(0), dst, 86_400_000_000_000) as u64,
            "ordinal" => match dst {
                1 => 0,
                1_000 => 1,
                1_000_000 => 2,
                1_000_000_000 => 3,
                60_000_000_000 => 4,
                3_600_000_000_000 => 5,
                _ => 6,
            },
            _ => return Ok(None),
        }));
    }
    if class.ends_with("/Unsafe;") {
        return Ok(Some(match &*c.name {
            "getUnsafe" => unsafe_singleton(vm),
            "compareAndSwapObject" | "compareAndSwapInt" | "compareAndSwapLong" | "compareAndSetObject" | "compareAndSetInt" | "compareAndSetLong" => 1,
            "objectFieldOffset" | "arrayBaseOffset" => 8,
            "arrayIndexScale" => 4,
            "allocateInstance" => vm.heap.new_obj("Ljava/lang/Object;") as u64,
            "park" | "unpark" | "fullFence" | "loadFence" | "storeFence" => 0,
            _ if c.name.starts_with("put") || c.name.starts_with("get") || c.name.starts_with("compare") => 0,
            _ => return Ok(None),
        }));
    }
    if c.name.as_ref() == "isTaskRoot" {
        return Ok(Some(1));
    }
    if class.contains("work/WorkRequest$Builder;") && !c.is_static && c.name.as_ref() == "<init>" {
        let spec = vm.heap.new_obj("Landroidx/work/impl/model/WorkSpec;");
        vm.heap.set_field(c.this(), Rc::from("workSpec"), spec as u64);
        return Ok(Some(0));
    }
    if c.name.as_ref() == "m" && c.key.as_ref().ends_with("(Ljava/util/ArrayList;I)Ljava/lang/Object;") {
        let i = c.int(1).max(0) as usize;
        let v = match vm.heap.get(c.obj(0)).map(|o| &o.native) {
            Some(Native::List(items)) => items.get(i).copied().unwrap_or(0) as u64,
            Some(Native::Array(items)) => items.get(i).copied().unwrap_or(0),
            _ => 0,
        };
        return Ok(Some(if v == 0 { s(vm, "") } else { v }));
    }
    if c.name.as_ref() == "get_cipher_names" {
        let names = [
            "TLS_AES_128_GCM_SHA256",
            "TLS_AES_256_GCM_SHA384",
            "TLS_CHACHA20_POLY1305_SHA256",
            "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256",
            "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256",
            "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384",
            "TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384",
            "TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256",
            "TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256",
        ];
        let items: Vec<u64> = names.iter().map(|n| s(vm, n) as u64).collect();
        return Ok(Some(vm.heap.new_array("[Ljava/lang/String;", items) as u64));
    }
    if c.name.as_ref() == "EVP_has_aes_hardware" {
        return Ok(Some(1));
    }
    if class.contains("TrustManagerFactory") {
        return Ok(Some(match &*c.name {
            "getDefaultAlgorithm" => s(vm, "PKIX"),
            "getInstance" => vm.heap.new_obj("Ljavax/net/ssl/TrustManagerFactory;") as u64,
            "init" => 0,
            "getTrustManagers" => {
                let tm = vm.heap.new_obj("Ljavax/net/ssl/X509TrustManager;");
                vm.heap.new_array("[Ljavax/net/ssl/TrustManager;", vec![tm as u64]) as u64
            }
            _ => return Ok(None),
        }));
    }
    if class.contains("KeyManagerFactory") {
        return Ok(Some(match &*c.name {
            "getDefaultAlgorithm" => s(vm, "PKIX"),
            "getInstance" => vm.heap.new_obj("Ljavax/net/ssl/KeyManagerFactory;") as u64,
            "init" => 0,
            "getKeyManagers" => vm.heap.new_array("[Ljavax/net/ssl/KeyManager;", Vec::new()) as u64,
            _ => return Ok(None),
        }));
    }
    if class.ends_with("X509TrustManager;") && !c.is_static {
        return Ok(Some(match &*c.name {
            "checkClientTrusted" | "checkServerTrusted" => 0,
            "getAcceptedIssuers" => vm.heap.new_array("[Ljava/security/cert/X509Certificate;", Vec::new()) as u64,
            _ => return Ok(None),
        }));
    }
    if class.contains("SSLContext") {
        return Ok(Some(match &*c.name {
            "getInstance" | "getDefault" => vm.heap.new_obj("Ljavax/net/ssl/SSLContext;") as u64,
            "init" => 0,
            "getSocketFactory" => vm.heap.new_obj("Ljavax/net/ssl/SSLSocketFactory;") as u64,
            "getServerSocketFactory" => vm.heap.new_obj("Ljavax/net/ssl/SSLServerSocketFactory;") as u64,
            "getProtocol" => s(vm, "TLS"),
            _ => return Ok(None),
        }));
    }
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
    if &*class == "Ljava/lang/Thread;" && c.is_static {
        match key {
            "setDefaultUncaughtExceptionHandler(Ljava/lang/Thread$UncaughtExceptionHandler;)V" => {
                vm.fw.uncaught = c.obj(0);
                return Ok(Some(0));
            }
            "getDefaultUncaughtExceptionHandler()Ljava/lang/Thread$UncaughtExceptionHandler;" => {
                if vm.fw.uncaught == 0 {
                    vm.fw.uncaught = vm.heap.new_obj("Ljava/lang/Thread$UncaughtExceptionHandler;");
                }
                return Ok(Some(vm.fw.uncaught as u64));
            }
            "currentThread()Ljava/lang/Thread;" => {
                if vm.fw.main_thread == 0 {
                    vm.fw.main_thread = vm.heap.new_obj("Ljava/lang/Thread;");
                }
                return Ok(Some(vm.fw.main_thread as u64));
            }
            _ => {}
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
            "getStackTrace()[Ljava/lang/StackTraceElement;" => return Ok(Some(stack_elements(vm) as u64)),
            "isAlive()Z" | "isInterrupted()Z" => return Ok(Some(0)),
            "getName()Ljava/lang/String;" => return Ok(Some(s(vm, "main"))),
            "getId()J" => return Ok(Some(1)),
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
    if !c.is_static && &*class == "Ljava/lang/Runtime;" {
        return Ok(Some(match &*c.name {
            "availableProcessors" => 8,
            "maxMemory" | "totalMemory" => 512 * 1024 * 1024,
            "freeMemory" => 256 * 1024 * 1024,
            "gc" | "runFinalization" | "halt" | "exit" | "addShutdownHook" | "removeShutdownHook" => 0,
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
    if c.class.as_ref() == "Ljava/lang/Long;" && name.starts_with("getLong") {
        let v = if c.param_count() >= 2 && c.param_char(1) == b'J' { c.long(1) } else { 0 };
        return Ok(Some(new_box(vm, BoxKind::Long, v as u64) as u64));
    }
    if c.class.as_ref() == "Ljava/lang/Integer;" && name.starts_with("getInteger") {
        let v = if c.param_count() >= 2 && c.param_char(1) == b'I' { c.int(1) } else { 0 };
        return Ok(Some(new_box(vm, BoxKind::Int, v as u32 as u64) as u64));
    }
    if c.class.as_ref() == "Ljava/lang/Boolean;" && name == "getBoolean" {
        return Ok(Some(new_box(vm, BoxKind::Bool, 0) as u64));
    }
    if c.class.as_ref() == "Ljava/net/IDN;" && (name == "toASCII" || name == "toUnicode") {
        let input = vm.str_of(c.obj(0)).unwrap_or_default();
        return Ok(Some(s(vm, &input)));
    }
    if c.class.as_ref() == "Ljava/lang/Character;" {
        let cp = c.int(0);
        return Ok(Some(match name {
            "charCount" => if cp > 0xFFFF { 2 } else { 1 },
            "isISOControl" => u64::from((0..=0x1F).contains(&cp) || (0x7F..=0x9F).contains(&cp)),
            "isDigit" => u64::from(char::from_u32(cp as u32).is_some_and(|ch| ch.is_ascii_digit())),
            "isLetter" => u64::from(char::from_u32(cp as u32).is_some_and(|ch| ch.is_alphabetic())),
            "isLetterOrDigit" => u64::from(char::from_u32(cp as u32).is_some_and(|ch| ch.is_alphanumeric())),
            "isWhitespace" | "isSpaceChar" => u64::from(char::from_u32(cp as u32).is_some_and(|ch| ch.is_whitespace())),
            "isLowerCase" => u64::from(char::from_u32(cp as u32).is_some_and(|ch| ch.is_lowercase())),
            "isUpperCase" => u64::from(char::from_u32(cp as u32).is_some_and(|ch| ch.is_uppercase())),
            "toLowerCase" => char::from_u32(cp as u32).and_then(|ch| ch.to_lowercase().next()).map(|ch| ch as u32).unwrap_or(cp as u32) as u64,
            "toUpperCase" => char::from_u32(cp as u32).and_then(|ch| ch.to_uppercase().next()).map(|ch| ch as u32).unwrap_or(cp as u32) as u64,
            "toChars" => {
                let ch = char::from_u32(cp as u32).unwrap_or('\u{FFFD}');
                let mut buf = [0u16; 2];
                let n = ch.encode_utf16(&mut buf);
                let items: Vec<u64> = n.iter().map(|u| *u as u64).collect();
                vm.heap.new_array("[C", items) as u64
            }
            _ => return Ok(None),
        }));
    }
    if c.class.as_ref() == "Ljava/nio/charset/Charset;" && name == "forName" {
        let o = vm.heap.new_obj("Ljava/nio/charset/Charset;");
        vm.heap.set_field(o, Rc::from("$name"), c.obj(0) as u64);
        return Ok(Some(o as u64));
    }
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
                let key = vm.str_of(c.obj(0)).unwrap_or_default();
                let known = match key.as_str() {
                    "java.io.tmpdir" | "TMPDIR" | "TMP" => Some("/data/local/tmp"),
                    "java.home" | "JAVA_HOME" => Some("/system"),
                    "os.name" => Some("Linux"),
                    "os.arch" => Some("aarch64"),
                    "os.version" => Some("14"),
                    "java.version" | "java.specification.version" | "java.vm.specification.version" => Some("17"),
                    "java.vm.name" => Some("Dalvik"),
                    "java.vm.vendor" | "java.vendor" => Some("nekodroid"),
                    "java.vm.version" => Some("2.1.0"),
                    "file.separator" => Some("/"),
                    "path.separator" => Some(":"),
                    "line.separator" => Some("\n"),
                    "user.home" | "HOME" => Some("/data/user/0"),
                    "user.dir" => Some("/"),
                    "user.name" => Some("android"),
                    "file.encoding" => Some("UTF-8"),
                    "PATH" => Some("/system/bin"),
                    "ANDROID_ROOT" => Some("/system"),
                    "ANDROID_DATA" => Some("/data"),
                    _ => None,
                };
                if let Some(v) = known {
                    s(vm, v)
                } else if name == "getProperty" && c.param_count() > 1 {
                    c.obj(1) as u64
                } else {
                    0
                }
            }
            "exit" => {
                vm.fw.exit_requested = true;
                0
            }
            "gc" | "runFinalization" | "loadLibrary" | "load" => 0,
            _ => return Ok(None),
        },
        "Ljava/lang/Runtime;" => match name {
            "getRuntime" => {
                let key: Rc<str> = Rc::from("Ljava/lang/Runtime;->runtime");
                if let Some(v) = vm.statics.get(&key).copied() {
                    v
                } else {
                    let o = vm.heap.new_obj("Ljava/lang/Runtime;") as u64;
                    vm.statics.insert(key, o);
                    o
                }
            }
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

fn time_unit(vm: &mut Vm, name: &str) -> u32 {
    let scale: u64 = match name {
        "NANOSECONDS" => 1,
        "MICROSECONDS" => 1_000,
        "MILLISECONDS" => 1_000_000,
        "SECONDS" => 1_000_000_000,
        "MINUTES" => 60_000_000_000,
        "HOURS" => 3_600_000_000_000,
        "DAYS" => 86_400_000_000_000,
        _ => 1,
    };
    let o = vm.heap.new_obj("Ljava/util/concurrent/TimeUnit;");
    vm.heap.set_field(o, Rc::from("$scale"), scale);
    o
}

fn convert_unit(dur: i64, src: i64, dst: i64) -> i64 {
    if src <= 0 || dst <= 0 || src == dst {
        return dur;
    }
    if src > dst {
        dur.saturating_mul(src / dst)
    } else {
        dur / (dst / src)
    }
}

pub fn get_static(vm: &mut Vm, class: &str, name: &str, ty: &str) -> VmResult<u64> {
    let full: Rc<str> = Rc::from(format!("{class}->{name}"));
    if let Some(v) = vm.statics.get(&full) {
        return Ok(*v);
    }
    vm.ensure_bundled_clinit(class)?;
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
        ("Ljava/io/File;", "separator") => s(vm, "/"),
        ("Ljava/io/File;", "pathSeparator") => s(vm, ":"),
        ("Ljava/io/File;", "separatorChar") => b'/' as u64,
        ("Ljava/io/File;", "pathSeparatorChar") => b':' as u64,
        ("Ljava/lang/System;", "lineSeparator") => s(vm, "\n"),
        ("Ljava/util/concurrent/TimeUnit;", name) => time_unit(vm, name) as u64,
        (class, "Empty") if class.contains("compose/runtime/") => super::compose::empty_slot(vm) as u64,
        ("Landroidx/lifecycle/ProcessLifecycleOwner;", "newInstance") => {
            let o = vm.heap.new_obj(class);
            let reg = vm.heap.new_obj("Landroidx/lifecycle/LifecycleRegistry;");
            vm.heap.set_field(o, Rc::from("registry"), reg as u64);
            o as u64
        }
        _ => {
            if let Some(v) = framework::get_static(vm, class, name)? {
                v
            } else if matches!(name, "INSTANCE" | "Companion" | "Default") {
                let owner = if name == "INSTANCE" { class } else { ty };
                if vm.bundled.contains_key(&(Rc::from(owner), Rc::from("<init>()V"))) {
                    let o = vm.heap.new_obj(owner);
                    vm.statics.insert(full.clone(), o as u64);
                    vm.run_singleton_init(owner, o)?;
                    return Ok(o as u64);
                } else if ty.starts_with('L') && !ty.starts_with("Ljava/lang/") {
                    vm.heap.new_obj(ty) as u64
                } else {
                    0
                }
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
