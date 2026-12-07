//! Dalvik interpreter: class registry, method resolution, all bytecode formats,
//! exceptions. Framework classes are dispatched to `native::invoke`.

use std::collections::HashMap;
use std::rc::Rc;

use super::dexfile::{ACC_STATIC, Code, Dex, EncValue};
use super::framework::FwState;
use super::heap::{Heap, Native};
use super::{catalog, hierarchy, native};

pub enum Flow {
    Throw(u32),
    Fatal(String),
}

pub type VmResult<T> = Result<T, Flow>;

#[derive(Debug)]
pub struct Method {
    pub class: Rc<str>,
    pub name: Rc<str>,
    pub key: Rc<str>,
    pub shorty: Rc<str>,
    pub access: u32,
    pub code: Option<Rc<Code>>,
    pub dex: usize,
}

impl Method {
    pub fn is_static(&self) -> bool {
        self.access & ACC_STATIC != 0
    }
}

#[derive(Debug)]
pub struct Class {
    pub name: Rc<str>,
    pub super_name: Option<Rc<str>>,
    pub interfaces: Vec<Rc<str>>,
    pub dex: usize,
    pub methods: Vec<Rc<Method>>,
    pub statics: Vec<(Rc<str>, Option<EncValue>)>,
    pub signature: Option<Rc<str>>,
}

#[derive(Clone)]
enum Resolved {
    App(Rc<Method>),
    Framework(Rc<str>),
}

pub struct NativeCall {
    /// First framework class in the receiver's hierarchy (or the static class).
    pub class: Rc<str>,
    pub name: Rc<str>,
    pub key: Rc<str>,
    pub shorty: Rc<str>,
    pub is_static: bool,
    pub args: Vec<u32>,
}

impl NativeCall {
    /// Word index of declared parameter `i` (0-based, excluding `this`).
    pub fn word(&self, i: usize) -> usize {
        let mut w = if self.is_static { 0 } else { 1 };
        for c in self.shorty.bytes().skip(1).take(i) {
            w += if c == b'J' || c == b'D' { 2 } else { 1 };
        }
        w
    }
    pub fn this(&self) -> u32 {
        self.args.first().copied().unwrap_or(0)
    }
    pub fn int(&self, i: usize) -> i32 {
        self.args.get(self.word(i)).copied().unwrap_or(0) as i32
    }
    pub fn obj(&self, i: usize) -> u32 {
        self.args.get(self.word(i)).copied().unwrap_or(0)
    }
    pub fn long(&self, i: usize) -> i64 {
        let w = self.word(i);
        let lo = self.args.get(w).copied().unwrap_or(0) as u64;
        let hi = self.args.get(w + 1).copied().unwrap_or(0) as u64;
        (lo | (hi << 32)) as i64
    }
    pub fn float(&self, i: usize) -> f32 {
        f32::from_bits(self.args.get(self.word(i)).copied().unwrap_or(0))
    }
    pub fn double(&self, i: usize) -> f64 {
        f64::from_bits(self.long(i) as u64)
    }
    pub fn param_count(&self) -> usize {
        self.shorty.len().saturating_sub(1)
    }
    pub fn param_char(&self, i: usize) -> u8 {
        self.shorty.as_bytes().get(i + 1).copied().unwrap_or(b'V')
    }
    pub fn ret_type(&self) -> &str {
        self.key.rsplit(')').next().unwrap_or("V")
    }
    pub fn param_types(&self) -> Vec<&str> {
        let inner = self.key.split_once('(').map(|(_, r)| r).and_then(|r| r.split_once(')')).map(|(p, _)| p).unwrap_or("");
        split_descriptors(inner)
    }
}

pub fn split_descriptors(mut s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    while !s.is_empty() {
        let b = s.as_bytes();
        let mut i = 0;
        while i < b.len() && b[i] == b'[' {
            i += 1;
        }
        let end = if i < b.len() && b[i] == b'L' { s[i..].find(';').map(|p| i + p + 1).unwrap_or(s.len()) } else { (i + 1).min(s.len()) };
        out.push(&s[..end]);
        s = &s[end..];
    }
    out
}

pub fn shorty_from_key(key: &str) -> String {
    let Some((_, rest)) = key.split_once('(') else { return "V".into() };
    let Some((params, ret)) = rest.split_once(')') else { return "V".into() };
    let short = |d: &str| -> char {
        match d.as_bytes().first() {
            Some(b'L') | Some(b'[') => 'L',
            Some(&c) => c as char,
            None => 'V',
        }
    };
    let mut s = String::new();
    s.push(short(ret));
    for p in split_descriptors(params) {
        s.push(short(p));
    }
    s
}

struct Frame {
    regs: Vec<u32>,
    pc: usize,
    result: u64,
    exception: u32,
    dex: usize,
    method: Rc<Method>,
}

impl Frame {
    #[inline]
    fn rw(&self, i: usize) -> u64 {
        self.regs[i] as u64 | ((self.regs[i + 1] as u64) << 32)
    }
    #[inline]
    fn setw(&mut self, i: usize, v: u64) {
        self.regs[i] = v as u32;
        self.regs[i + 1] = (v >> 32) as u32;
    }
}

pub struct Vm {
    pub dexes: Vec<Dex>,
    pub classes: HashMap<Rc<str>, Rc<Class>>,
    /// Bytecode for library classes we do not interpret as a whole. Used when a call has no HLE.
    pub(crate) bundled: HashMap<(Rc<str>, Rc<str>), Rc<Method>>,
    initialized: HashMap<Rc<str>, bool>,
    pub statics: HashMap<Rc<str>, u64>,
    pub heap: Heap,
    mcache: HashMap<(Rc<str>, Rc<str>), Resolved>,
    fcache: HashMap<(usize, u32), Option<Rc<str>>>,
    strcache: HashMap<(usize, u32), u32>,
    class_objs: HashMap<Rc<str>, u32>,
    pub depth: usize,
    pub steps: u64,
    pub step_limit: u64,
    pub trace: Vec<String>,
    trace_for: u32,
    pub fw: FwState,
}

const MAX_DEPTH: usize = 900;

impl Vm {
    pub fn new(dexes: Vec<Dex>, fw: FwState) -> Vm {
        let mut classes = HashMap::new();
        let mut bundled = HashMap::new();
        for (di, dex) in dexes.iter().enumerate() {
            for def in &dex.classes {
                if hierarchy::is_forced_framework(&def.name) {
                    let kotlin = (def.name.starts_with("Lkotlin/") || def.name.starts_with("Lkotlinx/"))
                        && !def.name.contains("/compose/");
                    for em in def.direct_methods.iter().chain(def.virtual_methods.iter()) {
                        let mid = &dex.methods[em.method_idx as usize];
                        let search = mid.name.as_ref() == "binarySearch" || mid.name.starts_with("binarySearch$");
                        let clinit = mid.name.as_ref() == "<clinit>";
                        if em.code.is_none() || (!kotlin && !search) || (clinit && !kotlin) {
                            continue;
                        }
                        bundled.entry((def.name.clone(), mid.key.clone())).or_insert_with(|| {
                            Rc::new(Method {
                                class: def.name.clone(),
                                name: mid.name.clone(),
                                key: mid.key.clone(),
                                shorty: dex.protos[mid.proto as usize].shorty.clone(),
                                access: em.access,
                                code: em.code.clone(),
                                dex: di,
                            })
                        });
                    }
                    continue;
                }
                if classes.contains_key(&def.name) {
                    continue;
                }
                let mut methods = Vec::new();
                for em in def.direct_methods.iter().chain(def.virtual_methods.iter()) {
                    let mid = &dex.methods[em.method_idx as usize];
                    methods.push(Rc::new(Method {
                        class: def.name.clone(),
                        name: mid.name.clone(),
                        key: mid.key.clone(),
                        shorty: dex.protos[mid.proto as usize].shorty.clone(),
                        access: em.access,
                        code: em.code.clone(),
                        dex: di,
                    }));
                }
                let statics = def
                    .static_fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| (dex.fields[f.field_idx as usize].name.clone(), def.static_values.get(i).cloned()))
                    .collect();
                classes.insert(
                    def.name.clone(),
                    Rc::new(Class {
                        name: def.name.clone(),
                        super_name: def.super_name.clone(),
                        interfaces: def.interfaces.clone(),
                        dex: di,
                        methods,
                        statics,
                        signature: def.signature.clone(),
                    }),
                );
            }
        }
        Vm {
            dexes,
            classes,
            bundled,
            initialized: HashMap::new(),
            statics: HashMap::new(),
            heap: Heap::default(),
            mcache: HashMap::new(),
            fcache: HashMap::new(),
            strcache: HashMap::new(),
            class_objs: HashMap::new(),
            depth: 0,
            steps: 0,
            step_limit: u64::MAX,
            trace: Vec::new(),
            trace_for: 0,
            fw,
        }
    }

    pub fn is_app_class(&self, name: &str) -> bool {
        self.classes.contains_key(name)
    }

    /// First non-app class in the superclass chain of `name`.
    pub fn framework_base(&self, name: &str) -> Rc<str> {
        let mut cur: Rc<str> = Rc::from(name);
        for _ in 0..64 {
            match self.classes.get(&cur).and_then(|c| c.super_name.clone()) {
                Some(s) if self.classes.contains_key(&cur) => cur = s,
                _ => break,
            }
        }
        cur
    }

    pub fn is_assignable(&self, from: &str, to: &str) -> bool {
        if from == to || to == "Ljava/lang/Object;" {
            return true;
        }
        if let Some(fe) = from.strip_prefix('[') {
            if let Some(te) = to.strip_prefix('[') {
                let is_ref = |s: &str| s.starts_with('L') || s.starts_with('[');
                return is_ref(fe) && is_ref(te) && self.is_assignable(fe, te);
            }
            return to == "Ljava/lang/Cloneable;" || to == "Ljava/io/Serializable;";
        }
        let mut stack: Vec<Rc<str>> = vec![Rc::from(from)];
        let mut seen = 0;
        while let Some(c) = stack.pop() {
            seen += 1;
            if &*c == to {
                return true;
            }
            if seen > 256 {
                break;
            }
            if let Some(cls) = self.classes.get(&c) {
                if let Some(s) = &cls.super_name {
                    stack.push(s.clone());
                }
                stack.extend(cls.interfaces.iter().cloned());
            } else {
                stack.extend(hierarchy::parents(&c).iter().map(|p| Rc::from(*p)));
            }
        }
        false
    }

    pub fn instance_of(&self, obj: u32, ty: &str) -> bool {
        match self.heap.class_of(obj) {
            Some(c) => self.is_assignable(&c, ty),
            None => false,
        }
    }

    pub fn ensure_init(&mut self, name: &str) -> VmResult<()> {
        let Some(cls) = self.classes.get(name).cloned() else { return Ok(()) };
        if self.initialized.contains_key(&cls.name) {
            return Ok(());
        }
        self.initialized.insert(cls.name.clone(), false);
        if let Some(s) = &cls.super_name {
            self.ensure_init(s)?;
        }
        for (fname, val) in &cls.statics {
            let v = match val {
                Some(EncValue::Int(x)) => *x as u32 as u64,
                Some(EncValue::Long(x)) => *x as u64,
                Some(EncValue::Float(x)) => x.to_bits() as u64,
                Some(EncValue::Double(x)) => x.to_bits(),
                Some(EncValue::Bool(b)) => *b as u64,
                Some(EncValue::Str(idx)) => self.const_string(cls.dex, *idx) as u64,
                Some(EncValue::Type(idx)) => {
                    let t = self.dexes[cls.dex].types[*idx as usize].clone();
                    self.class_object(&t) as u64
                }
                _ => 0,
            };
            self.statics.insert(Rc::from(format!("{}->{}", cls.name, fname)), v);
        }
        if let Some(m) = cls.methods.iter().find(|m| &*m.name == "<clinit>").cloned() {
            self.execute(&m, &[])?;
        }
        self.initialized.insert(cls.name.clone(), true);
        Ok(())
    }

    pub fn const_string(&mut self, dex: usize, idx: u32) -> u32 {
        if let Some(&r) = self.strcache.get(&(dex, idx)) {
            return r;
        }
        let s = self.dexes[dex].strings.get(idx as usize).cloned().unwrap_or_else(|| Rc::from(""));
        let c = self.heap.intern_class("Ljava/lang/String;");
        let r = self.heap.alloc(c, Native::Str(s));
        self.strcache.insert((dex, idx), r);
        r
    }

    pub fn class_object(&mut self, desc: &str) -> u32 {
        if let Some(&r) = self.class_objs.get(desc) {
            return r;
        }
        let c = self.heap.intern_class("Ljava/lang/Class;");
        let name = self.heap.intern_class(desc);
        let r = self.heap.alloc(c, Native::Class(name.clone()));
        self.class_objs.insert(name, r);
        r
    }

    pub fn throw_new(&mut self, class: &str, msg: &str) -> Flow {
        let o = self.heap.new_obj(class);
        if !msg.is_empty() {
            let m = self.heap.new_str(msg);
            self.heap.set_field(o, Rc::from("$msg"), m as u64);
        }
        Flow::Throw(o)
    }

    pub fn npe(&mut self, msg: &str) -> Flow {
        self.throw_new("Ljava/lang/NullPointerException;", msg)
    }

    fn resolve(&mut self, start: &Rc<str>, key: &Rc<str>) -> Resolved {
        let ck = (start.clone(), key.clone());
        if let Some(r) = self.mcache.get(&ck) {
            return r.clone();
        }
        let mut cur = Some(start.clone());
        let mut fw: Option<Rc<str>> = None;
        let mut ifaces: Vec<Rc<str>> = Vec::new();
        let mut found: Option<Rc<Method>> = None;
        while let Some(c) = cur {
            match self.classes.get(&c) {
                Some(cls) => {
                    if let Some(m) = cls.methods.iter().find(|m| m.key == *key && m.code.is_some()) {
                        found = Some(m.clone());
                        break;
                    }
                    ifaces.extend(cls.interfaces.iter().cloned());
                    cur = cls.super_name.clone();
                }
                None => {
                    fw = Some(c);
                    break;
                }
            }
        }
        if found.is_none() {
            let mut seen = 0;
            while let Some(i) = ifaces.pop() {
                seen += 1;
                if seen > 128 {
                    break;
                }
                if let Some(cls) = self.classes.get(&i) {
                    if let Some(m) = cls.methods.iter().find(|m| m.key == *key && m.code.is_some() && !m.is_static()) {
                        found = Some(m.clone());
                        break;
                    }
                    ifaces.extend(cls.interfaces.iter().cloned());
                }
            }
        }
        let r = match found {
            Some(m) => Resolved::App(m),
            None => Resolved::Framework(fw.unwrap_or_else(|| start.clone())),
        };
        self.mcache.insert(ck, r.clone());
        r
    }

    /// Virtual call from native code (listeners, toString, Runnable.run, ...).
    pub fn call_virtual(&mut self, obj: u32, key: &str, args: &[u32]) -> VmResult<u64> {
        if obj == 0 {
            return Err(self.npe(key));
        }
        let class = self.heap.class_of(obj).ok_or_else(|| Flow::Fatal("dangling reference".into()))?;
        let key: Rc<str> = Rc::from(key);
        let mut full = Vec::with_capacity(args.len() + 1);
        full.push(obj);
        full.extend_from_slice(args);
        match self.resolve(&class, &key) {
            Resolved::App(m) => self.execute(&m, &full),
            Resolved::Framework(fc) => {
                let name: Rc<str> = Rc::from(key.split('(').next().unwrap_or(""));
                let shorty: Rc<str> = Rc::from(shorty_from_key(&key));
                native::invoke(self, &NativeCall { class: fc, name, key, shorty, is_static: false, args: full })
            }
        }
    }

    pub fn has_app_method(&mut self, obj: u32, key: &str) -> bool {
        let Some(class) = self.heap.class_of(obj) else { return false };
        matches!(self.resolve(&class, &Rc::from(key)), Resolved::App(_))
    }

    pub fn call_static(&mut self, class: &str, key: &str, args: &[u32]) -> VmResult<u64> {
        self.ensure_init(class)?;
        let c: Rc<str> = Rc::from(class);
        let k: Rc<str> = Rc::from(key);
        match self.resolve(&c, &k) {
            Resolved::App(m) => self.execute(&m, args),
            Resolved::Framework(fc) => {
                let name: Rc<str> = Rc::from(key.split('(').next().unwrap_or(""));
                let shorty: Rc<str> = Rc::from(shorty_from_key(key));
                native::invoke(self, &NativeCall { class: fc, name, key: k, shorty, is_static: true, args: args.to_vec() })
            }
        }
    }

    /// Allocates an object of `class` and runs the constructor with `key` if present.
    pub fn construct(&mut self, class: &str, key: &str, args: &[u32]) -> VmResult<u32> {
        self.ensure_init(class)?;
        let c = self.heap.intern_class(class);
        let obj = self.heap.alloc(c.clone(), Native::None);
        let k: Rc<str> = Rc::from(key);
        let mut full = vec![obj];
        full.extend_from_slice(args);
        match self.resolve(&c, &k) {
            Resolved::App(m) => {
                self.execute(&m, &full)?;
            }
            Resolved::Framework(fc) => {
                let shorty: Rc<str> = Rc::from(shorty_from_key(key));
                native::invoke(self, &NativeCall { class: fc, name: Rc::from("<init>"), key: k, shorty, is_static: false, args: full })?;
            }
        }
        Ok(obj)
    }

    pub(crate) fn ensure_bundled_clinit(&mut self, class: &str) -> VmResult<()> {
        let mark: Rc<str> = Rc::from(format!("<bundled-clinit>{class}"));
        if self.statics.contains_key(&mark) {
            return Ok(());
        }
        self.statics.insert(mark, 1);
        let key = (Rc::from(class), Rc::from("<clinit>()V"));
        if let Some(m) = self.bundled.get(&key).cloned() {
            self.execute(&m, &[])?;
        }
        Ok(())
    }

    pub(crate) fn run_singleton_init(&mut self, class: &str, obj: u32) -> VmResult<bool> {
        let key = (Rc::from(class), Rc::from("<init>()V"));
        let Some(m) = self.bundled.get(&key).cloned() else {
            return Ok(false);
        };
        self.execute(&m, &[obj])?;
        Ok(true)
    }

    pub fn execute(&mut self, m: &Rc<Method>, args: &[u32]) -> VmResult<u64> {
        let Some(code) = m.code.clone() else {
            return Err(Flow::Fatal(format!("no code for {}->{}", m.class, m.key)));
        };
        if self.depth >= MAX_DEPTH {
            return Err(self.throw_new("Ljava/lang/StackOverflowError;", "stack size exceeded"));
        }
        self.depth += 1;
        let r = self.run_frame(m, &code, args);
        self.depth -= 1;
        r
    }

    fn run_frame(&mut self, m: &Rc<Method>, code: &Rc<Code>, args: &[u32]) -> VmResult<u64> {
        let n = code.regs as usize;
        let ins = (code.ins as usize).min(n);
        let mut f = Frame { regs: vec![0; n.max(1)], pc: 0, result: 0, exception: 0, dex: m.dex, method: m.clone() };
        let start = n - ins;
        for (i, &a) in args.iter().take(ins).enumerate() {
            f.regs[start + i] = a;
        }
        let insns: &[u16] = &code.insns;
        loop {
            match self.step(&mut f, insns) {
                Ok(None) => {}
                Ok(Some(v)) => return Ok(v),
                Err(Flow::Throw(ex)) => {
                    let cls = self.heap.class_of(ex).unwrap_or_else(|| Rc::from("Ljava/lang/Throwable;"));
                    match self.find_handler(code, f.pc as u32, &cls) {
                        Some(addr) => {
                            f.exception = ex;
                            f.pc = addr as usize;
                        }
                        None => {
                            if self.trace_for != ex {
                                self.trace_for = ex;
                                self.trace.clear();
                            }
                            if self.trace.len() < 24 {
                                self.trace.push(format!("{}.{} (pc {})", pretty_class(&m.class), m.name, f.pc));
                            }
                            return Err(Flow::Throw(ex));
                        }
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn find_handler(&self, code: &Code, pc: u32, ex_class: &str) -> Option<u32> {
        let t = code.tries.iter().find(|t| pc >= t.start && pc < t.end)?;
        t.handlers.iter().find(|h| h.ty.as_ref().is_none_or(|ty| self.is_assignable(ex_class, ty))).map(|h| h.addr)
    }

    fn static_key(&mut self, dex: usize, idx: u32) -> VmResult<Option<Rc<str>>> {
        if let Some(k) = self.fcache.get(&(dex, idx)) {
            return Ok(k.clone());
        }
        let (class, name) = {
            let f = &self.dexes[dex].fields[idx as usize];
            (f.class.clone(), f.name.clone())
        };
        let mut todo = vec![class];
        let mut key = None;
        let mut guard = 0;
        while let Some(c) = todo.pop() {
            guard += 1;
            if guard > 128 {
                break;
            }
            let Some(cls) = self.classes.get(&c).cloned() else { continue };
            if cls.statics.iter().any(|(n, _)| *n == name) {
                self.ensure_init(&cls.name)?;
                key = Some(Rc::from(format!("{}->{}", cls.name, name)));
                break;
            }
            todo.extend(cls.interfaces.iter().cloned());
            if let Some(s) = &cls.super_name {
                todo.push(s.clone());
            }
        }
        self.fcache.insert((dex, idx), key.clone());
        Ok(key)
    }

    fn invoke(&mut self, f: &mut Frame, kind: u8, midx: u32, args: Vec<u32>) -> VmResult<()> {
        let (class, key, name, shorty) = {
            let d = &self.dexes[f.dex];
            let m = &d.methods[midx as usize];
            (m.class.clone(), m.key.clone(), m.name.clone(), d.protos[m.proto as usize].shorty.clone())
        };
        if name.as_ref() == "toCanonicalHost" {
            let raw = self.str_of(args.first().copied().unwrap_or(0)).unwrap_or_default();
            let plain = !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
            f.result = if plain { native::s(self, &raw.to_ascii_lowercase()) } else { 0 };
            return Ok(());
        }
        let res = match kind {
            3 => {
                self.ensure_init(&class)?;
                self.resolve(&class, &key)
            }
            2 => self.resolve(&class, &key),
            1 => {
                let sup = self.classes.get(&f.method.class).and_then(|c| c.super_name.clone());
                match sup {
                    Some(s) => self.resolve(&s, &key),
                    None => Resolved::Framework(class.clone()),
                }
            }
            _ => {
                let recv = args.first().copied().unwrap_or(0);
                if recv == 0 {
                    let unbox = matches!(
                        name.as_ref(),
                        "booleanValue" | "intValue" | "longValue" | "floatValue" | "doubleValue" | "byteValue" | "shortValue" | "charValue"
                    );
                    let soft = self.fw.compose_parent != 0
                        && (name.starts_with("get")
                            || matches!(name.as_ref(), "size" | "isEmpty" | "iterator" | "hasNext" | "next" | "equals"));
                    if self.fw.compose_parent != 0 && (name.as_ref() == "append" || name.starts_with("append$")) {
                        let b = self.heap.new_obj("Ljava/lang/StringBuilder;");
                        if let Some(o) = self.heap.get_mut(b) {
                            o.native = Native::Builder(String::new());
                        }
                        f.result = b as u64;
                        return Ok(());
                    }
                    if self.fw.compose_parent != 0 && matches!(name.as_ref(), "toString" | "toLowerCase" | "toUpperCase" | "trim") {
                        f.result = self.heap.new_str("") as u64;
                        return Ok(());
                    }
                    if self.fw.compose_parent != 0 && matches!(name.as_ref(), "length" | "isBlank" | "isEmpty") {
                        f.result = if name.as_ref() == "length" { 0 } else { 1 };
                        return Ok(());
                    }
                    if class.contains("splashscreen/") || unbox || soft {
                        f.result = if name.as_ref() == "isEmpty" { 1 } else { 0 };
                        return Ok(());
                    }
                    return Err(self.npe(&format!("Attempt to invoke {}.{} on a null object reference", pretty_class(&class), name)));
                }
                let rc = self.heap.class_of(recv).ok_or_else(|| Flow::Fatal("dangling reference".into()))?;
                self.resolve(&rc, &key)
            }
        };
        f.result = match res {
            Resolved::App(m) => {
                if self.fw.compose_parent != 0 && Self::compose_layout(&name) {
                    let call = NativeCall { class: class.clone(), name: name.clone(), key: key.clone(), shorty, is_static: kind == 3, args: args.clone() };
                    if let Some(v) = super::compose::call(self, &call)? {
                        v
                    } else {
                        self.compose_or_run(&m, &args)?
                    }
                } else {
                    self.compose_or_run(&m, &args)?
                }
            }
            Resolved::Framework(fc) => {
                let call = NativeCall { class: fc.clone(), name, key: key.clone(), shorty, is_static: kind == 3, args };
                if let Some(v) = native::dispatch(self, &call)? {
                    v
                } else if let Some(m) = self
                    .bundled
                    .get(&(fc, key.clone()))
                    .cloned()
                    .or_else(|| self.bundled.get(&(class, key)).cloned())
                {
                    self.compose_or_run(&m, &call.args)?
                } else {
                    native::lenient(self, &call)
                }
            }
        };
        Ok(())
    }

    fn compose_layout(name: &str) -> bool {
        name.starts_with("LazyColumn")
            || name.starts_with("LazyRow")
            || name.starts_with("LazyVerticalGrid")
            || name == "item"
            || name.starts_with("item$")
            || name == "items"
            || name.starts_with("items$")
    }

    /// A composable that throws would erase the rest of the screen. Keep drawing.
    fn compose_or_run(&mut self, method: &Rc<Method>, args: &[u32]) -> VmResult<u64> {
        if self.fw.compose_parent != 0 {
            let class = method.class.as_ref();
            if class.contains("serialization/") || class.contains("/okhttp") || class.contains("/ktor") {
                return Ok(0);
            }
            if class.contains("coil") {
                let key = method.key.as_ref();
                let ui = key.contains("Lazy") || key.contains("Image") || key.contains("Column") || key.contains("Row") || key.contains("Text");
                if !ui {
                    return Ok(0);
                }
            }
        }
        match self.execute(method, args) {
            Ok(v) => Ok(v),
            Err(Flow::Throw(_)) if self.fw.compose_parent != 0 => {
                if method.name.as_ref().starts_with("HomeSectionItem") {
                    catalog::section_fallback(self, args);
                }
                Ok(0)
            }
            Err(err) => Err(err),
        }
    }

    fn array_index(&mut self, arr: u32, idx: i32) -> VmResult<usize> {
        if arr == 0 {
            return Err(self.npe("array is null"));
        }
        let len = self.heap.array(arr).map(|a| a.len()).unwrap_or(0);
        if idx < 0 || idx as usize >= len {
            return Err(self.throw_new("Ljava/lang/ArrayIndexOutOfBoundsException;", &format!("length={len}; index={idx}")));
        }
        Ok(idx as usize)
    }

    fn int_op(&mut self, k: u16, x: i32, y: i32) -> VmResult<i32> {
        Ok(match k {
            0 => x.wrapping_add(y),
            1 => x.wrapping_sub(y),
            2 => x.wrapping_mul(y),
            3 | 4 => {
                if y == 0 {
                    return Err(self.throw_new("Ljava/lang/ArithmeticException;", "divide by zero"));
                }
                if k == 3 { x.wrapping_div(y) } else { x.wrapping_rem(y) }
            }
            5 => x & y,
            6 => x | y,
            7 => x ^ y,
            8 => x.wrapping_shl(y as u32 & 31),
            9 => x.wrapping_shr(y as u32 & 31),
            10 => ((x as u32) >> (y as u32 & 31)) as i32,
            _ => y.wrapping_sub(x),
        })
    }

    fn long_op(&mut self, k: u16, x: i64, y: i64) -> VmResult<i64> {
        Ok(match k {
            0 => x.wrapping_add(y),
            1 => x.wrapping_sub(y),
            2 => x.wrapping_mul(y),
            3 | 4 => {
                if y == 0 {
                    return Err(self.throw_new("Ljava/lang/ArithmeticException;", "divide by zero"));
                }
                if k == 3 { x.wrapping_div(y) } else { x.wrapping_rem(y) }
            }
            5 => x & y,
            6 => x | y,
            7 => x ^ y,
            8 => x.wrapping_shl(y as u32 & 63),
            9 => x.wrapping_shr(y as u32 & 63),
            _ => ((x as u64) >> (y as u32 & 63)) as i64,
        })
    }

    fn binop(&mut self, f: &mut Frame, k: u16, dst: usize, b: usize, c: usize) -> VmResult<()> {
        match k {
            0..=10 => {
                let v = self.int_op(k, f.regs[b] as i32, f.regs[c] as i32)?;
                f.regs[dst] = v as u32;
            }
            11..=21 => {
                let x = f.rw(b) as i64;
                let y = if k >= 19 { f.regs[c] as i32 as i64 } else { f.rw(c) as i64 };
                let v = self.long_op(k - 11, x, y)?;
                f.setw(dst, v as u64);
            }
            22..=26 => {
                let (x, y) = (f32::from_bits(f.regs[b]), f32::from_bits(f.regs[c]));
                let v = match k - 22 {
                    0 => x + y,
                    1 => x - y,
                    2 => x * y,
                    3 => x / y,
                    _ => x % y,
                };
                f.regs[dst] = v.to_bits();
            }
            _ => {
                let (x, y) = (f64::from_bits(f.rw(b)), f64::from_bits(f.rw(c)));
                let v = match k - 27 {
                    0 => x + y,
                    1 => x - y,
                    2 => x * y,
                    3 => x / y,
                    _ => x % y,
                };
                f.setw(dst, v.to_bits());
            }
        }
        Ok(())
    }

    fn step(&mut self, f: &mut Frame, insns: &[u16]) -> VmResult<Option<u64>> {
        self.steps += 1;
        if self.steps > self.step_limit {
            return Err(Flow::Fatal("Application Not Responding: instruction budget exhausted (infinite loop?)".into()));
        }
        let pc = f.pc;
        let ins = *insns.get(pc).ok_or_else(|| Flow::Fatal(format!("pc {pc} out of range in {}->{}", f.method.class, f.method.key)))?;
        let op = ins & 0xff;
        let aa = (ins >> 8) as usize;
        let a = ((ins >> 8) & 0xf) as usize;
        let b = (ins >> 12) as usize;
        let w = |i: usize| insns.get(pc + i).copied().unwrap_or(0);
        let lit32 = || (w(1) as u32 | ((w(2) as u32) << 16)) as i32;
        let jump = |f: &mut Frame, off: i32| f.pc = (pc as i64 + off as i64) as usize;
        match op {
            0x00 => f.pc += 1,
            0x01 | 0x07 => {
                f.regs[a] = f.regs[b];
                f.pc += 1;
            }
            0x02 | 0x08 => {
                f.regs[aa] = f.regs[w(1) as usize];
                f.pc += 2;
            }
            0x03 | 0x09 => {
                f.regs[w(1) as usize] = f.regs[w(2) as usize];
                f.pc += 3;
            }
            0x04 => {
                let v = f.rw(b);
                f.setw(a, v);
                f.pc += 1;
            }
            0x05 => {
                let v = f.rw(w(1) as usize);
                f.setw(aa, v);
                f.pc += 2;
            }
            0x06 => {
                let v = f.rw(w(2) as usize);
                f.setw(w(1) as usize, v);
                f.pc += 3;
            }
            0x0a | 0x0c => {
                f.regs[aa] = f.result as u32;
                f.pc += 1;
            }
            0x0b => {
                let v = f.result;
                f.setw(aa, v);
                f.pc += 1;
            }
            0x0d => {
                f.regs[aa] = f.exception;
                f.pc += 1;
            }
            0x0e => return Ok(Some(0)),
            0x0f | 0x11 => return Ok(Some(f.regs[aa] as u64)),
            0x10 => return Ok(Some(f.rw(aa))),
            0x12 => {
                f.regs[a] = ((ins as i16) >> 12) as i32 as u32;
                f.pc += 1;
            }
            0x13 => {
                f.regs[aa] = w(1) as i16 as i32 as u32;
                f.pc += 2;
            }
            0x14 => {
                f.regs[aa] = lit32() as u32;
                f.pc += 3;
            }
            0x15 => {
                f.regs[aa] = (w(1) as u32) << 16;
                f.pc += 2;
            }
            0x16 => {
                f.setw(aa, w(1) as i16 as i64 as u64);
                f.pc += 2;
            }
            0x17 => {
                f.setw(aa, lit32() as i64 as u64);
                f.pc += 3;
            }
            0x18 => {
                let v = w(1) as u64 | (w(2) as u64) << 16 | (w(3) as u64) << 32 | (w(4) as u64) << 48;
                f.setw(aa, v);
                f.pc += 5;
            }
            0x19 => {
                f.setw(aa, (w(1) as u64) << 48);
                f.pc += 2;
            }
            0x1a => {
                f.regs[aa] = self.const_string(f.dex, w(1) as u32);
                f.pc += 2;
            }
            0x1b => {
                f.regs[aa] = self.const_string(f.dex, lit32() as u32);
                f.pc += 3;
            }
            0x1c => {
                let t = self.dexes[f.dex].types[w(1) as usize].clone();
                f.regs[aa] = self.class_object(&t);
                f.pc += 2;
            }
            0x1d | 0x1e => f.pc += 1,
            0x1f => f.pc += 2,
            0x20 => {
                let t = self.dexes[f.dex].types[w(1) as usize].clone();
                let o = f.regs[b];
                f.regs[a] = (o != 0 && self.instance_of(o, &t)) as u32;
                f.pc += 2;
            }
            0x21 => {
                let o = f.regs[b];
                if o == 0 {
                    return Err(self.npe("Attempt to get length of null array"));
                }
                f.regs[a] = self.heap.array(o).map(|v| v.len()).unwrap_or(0) as u32;
                f.pc += 1;
            }
            0x22 => {
                let t = self.dexes[f.dex].types[w(1) as usize].clone();
                self.ensure_init(&t)?;
                f.regs[aa] = self.heap.alloc(t, Native::None);
                f.pc += 2;
            }
            0x23 => {
                let t = self.dexes[f.dex].types[w(1) as usize].clone();
                let n = f.regs[b] as i32;
                if n < 0 {
                    return Err(self.throw_new("Ljava/lang/NegativeArraySizeException;", &n.to_string()));
                }
                f.regs[a] = self.heap.alloc(t, Native::Array(vec![0; n as usize]));
                f.pc += 2;
            }
            0x24 | 0x25 => {
                let t = self.dexes[f.dex].types[w(1) as usize].clone();
                let regs: Vec<usize> = if op == 0x24 {
                    let g = w(2) as usize;
                    [g & 0xf, (g >> 4) & 0xf, (g >> 8) & 0xf, (g >> 12) & 0xf, a].into_iter().take(b).collect()
                } else {
                    (0..aa).map(|i| w(2) as usize + i).collect()
                };
                let data = regs.iter().map(|&r| f.regs[r] as u64).collect();
                f.result = self.heap.alloc(t, Native::Array(data)) as u64;
                f.pc += 3;
            }
            0x26 => {
                let arr = f.regs[aa];
                let p = (pc as i64 + lit32() as i64) as usize;
                let width = insns.get(p + 1).copied().unwrap_or(0) as usize;
                let size = insns.get(p + 2).copied().unwrap_or(0) as usize | (insns.get(p + 3).copied().unwrap_or(0) as usize) << 16;
                let bytes: Vec<u8> = insns.get(p + 4..).unwrap_or(&[]).iter().flat_map(|x| x.to_le_bytes()).take(width * size).collect();
                let Some(dst) = self.heap.array_mut(arr) else { return Err(self.npe("fill-array-data on null")) };
                for i in 0..size.min(dst.len()) {
                    let chunk = &bytes[i * width..(i + 1) * width];
                    let mut v = 0u64;
                    for (j, by) in chunk.iter().enumerate() {
                        v |= (*by as u64) << (8 * j);
                    }
                    dst[i] = match width {
                        1 => v as u8 as i8 as i32 as u32 as u64,
                        2 => v as u16 as i16 as i32 as u32 as u64,
                        _ => v,
                    };
                }
                f.pc += 3;
            }
            0x27 => {
                let ex = f.regs[aa];
                if ex == 0 {
                    return Err(self.npe("throw with null exception"));
                }
                return Err(Flow::Throw(ex));
            }
            0x28 => jump(f, (aa as u8 as i8) as i32),
            0x29 => jump(f, w(1) as i16 as i32),
            0x2a => jump(f, lit32()),
            0x2b | 0x2c => {
                let v = f.regs[aa] as i32;
                let p = (pc as i64 + lit32() as i64) as usize;
                let rd = |i: usize| insns.get(p + i).copied().unwrap_or(0);
                let rd32 = |i: usize| (rd(i) as u32 | (rd(i + 1) as u32) << 16) as i32;
                let size = rd(1) as usize;
                let mut target = None;
                if op == 0x2b {
                    let first = rd32(2);
                    let idx = (v as i64) - first as i64;
                    if idx >= 0 && (idx as usize) < size {
                        target = Some(rd32(4 + idx as usize * 2));
                    }
                } else {
                    for i in 0..size {
                        if rd32(2 + i * 2) == v {
                            target = Some(rd32(2 + size * 2 + i * 2));
                            break;
                        }
                    }
                }
                match target {
                    Some(t) => jump(f, t),
                    None => f.pc += 3,
                }
            }
            0x2d..=0x31 => {
                let (bb, cc) = ((w(1) & 0xff) as usize, (w(1) >> 8) as usize);
                let r = match op {
                    0x2d | 0x2e => {
                        let (x, y) = (f32::from_bits(f.regs[bb]), f32::from_bits(f.regs[cc]));
                        fcmp(x as f64, y as f64, op == 0x2e)
                    }
                    0x2f | 0x30 => fcmp(f64::from_bits(f.rw(bb)), f64::from_bits(f.rw(cc)), op == 0x30),
                    _ => (f.rw(bb) as i64).cmp(&(f.rw(cc) as i64)) as i32,
                };
                f.regs[aa] = r as u32;
                f.pc += 2;
            }
            0x32..=0x37 => {
                let (x, y) = (f.regs[a] as i32, f.regs[b] as i32);
                if cond(op - 0x32, x, y) {
                    jump(f, w(1) as i16 as i32);
                } else {
                    f.pc += 2;
                }
            }
            0x38..=0x3d => {
                if cond(op - 0x38, f.regs[aa] as i32, 0) {
                    jump(f, w(1) as i16 as i32);
                } else {
                    f.pc += 2;
                }
            }
            0x44..=0x51 => {
                let (bb, cc) = ((w(1) & 0xff) as usize, (w(1) >> 8) as usize);
                let arr = f.regs[bb];
                if arr == 0 && self.fw.compose_parent != 0 {
                    if op < 0x4b {
                        let k = (op - 0x44) % 7;
                        if k == 1 {
                            f.setw(aa, 0);
                        } else {
                            f.regs[aa] = 0;
                        }
                    }
                } else {
                let idx = self.array_index(arr, f.regs[cc] as i32)?;
                let k = (op - 0x44) % 7;
                if op < 0x4b {
                    let v = self.heap.array(arr).map(|d| d[idx]).unwrap_or(0);
                    if k == 1 {
                        f.setw(aa, v);
                    } else {
                        f.regs[aa] = v as u32;
                    }
                } else {
                    let v = match k {
                        1 => f.rw(aa),
                        4 => f.regs[aa] as u8 as i8 as i32 as u32 as u64,
                        5 => f.regs[aa] as u16 as u64,
                        6 => f.regs[aa] as u16 as i16 as i32 as u32 as u64,
                        _ => f.regs[aa] as u64,
                    };
                    if let Some(d) = self.heap.array_mut(arr) {
                        d[idx] = v;
                    }
                }
                }
                f.pc += 2;
            }
            0x52..=0x5f => {
                let obj = f.regs[b];
                let name = self.dexes[f.dex].fields[w(1) as usize].name.clone();
                let wide = (op - 0x52) % 7 == 1;
                if obj == 0 {
                    if self.fw.compose_parent != 0 {
                        if wide {
                            f.setw(a, 0);
                        } else {
                            f.regs[a] = 0;
                        }
                    } else {
                        return Err(self.npe(&format!("Attempt to access field '{name}' on a null object reference")));
                    }
                } else if op < 0x59 {
                    let mut v = self.heap.field(obj, &name);
                    if v == 0 && name.as_ref() == "immediate" {
                        let cl = self.heap.class_of(obj).unwrap_or_else(|| Rc::from(""));
                        if cl.starts_with("Lkotlinx/coroutines/") || cl.contains("Dispatcher") {
                            v = obj as u64;
                        }
                    }
                    if v == 0 && {
                        let lower = name.to_ascii_lowercase();
                        lower.contains("lifecycle") || lower == "registry"
                    } {
                        let reg = self.heap.new_obj("Landroidx/lifecycle/LifecycleRegistry;");
                        self.heap.set_field(obj, name.clone(), reg as u64);
                        v = reg as u64;
                    }
                    if v == 0 && op == 0x54 {
                        let ty = self.dexes[f.dex].fields[w(1) as usize].ty.clone();
                        if ty.contains("/lifecycle/") {
                            let created = self.heap.new_obj(&ty);
                            self.heap.set_field(obj, name.clone(), created as u64);
                            v = created as u64;
                        }
                    }
                    // Compose reads Typography.bodySmall and ColorScheme fields off objects
                    // this runtime never constructed. While a composition is on screen, a
                    // missing object field becomes an empty instance of its declared type.
                    if v == 0 && op == 0x54 && self.fw.compose_parent != 0 {
                        let ty = self.dexes[f.dex].fields[w(1) as usize].ty.clone();
                        if ty.starts_with('L') && !ty.starts_with("Ljava/lang/") {
                            let created = self.heap.new_obj(&ty);
                            self.heap.set_field(obj, name.clone(), created as u64);
                            v = created as u64;
                        }
                    }
                    if wide {
                        f.setw(a, v);
                    } else {
                        f.regs[a] = v as u32;
                    }
                } else {
                    let v = if wide { f.rw(a) } else { f.regs[a] as u64 };
                    self.heap.set_field(obj, name, v);
                }
                f.pc += 2;
            }
            0x60..=0x6d => {
                let idx = w(1) as u32;
                let wide = (op - 0x60) % 7 == 1;
                let key = self.static_key(f.dex, idx)?;
                if op < 0x67 {
                    let v = match &key {
                        Some(k) => self.statics.get(k).copied().unwrap_or(0),
                        None => {
                            let (c, n, t) = {
                                let fd = &self.dexes[f.dex].fields[idx as usize];
                                (fd.class.clone(), fd.name.clone(), fd.ty.clone())
                            };
                            native::get_static(self, &c, &n, &t)?
                        }
                    };
                    if wide {
                        f.setw(aa, v);
                    } else {
                        f.regs[aa] = v as u32;
                    }
                } else {
                    let v = if wide { f.rw(aa) } else { f.regs[aa] as u64 };
                    let k = match key {
                        Some(k) => k,
                        None => {
                            let fd = &self.dexes[f.dex].fields[idx as usize];
                            Rc::from(format!("{}->{}", fd.class, fd.name))
                        }
                    };
                    self.statics.insert(k, v);
                }
                f.pc += 2;
            }
            0x6e..=0x72 => {
                let g = w(2) as usize;
                let args: Vec<u32> = [g & 0xf, (g >> 4) & 0xf, (g >> 8) & 0xf, (g >> 12) & 0xf, a].into_iter().take(b).map(|r| f.regs[r]).collect();
                self.invoke(f, (op - 0x6e) as u8, w(1) as u32, args)?;
                f.pc += 3;
            }
            0x74..=0x78 => {
                let first = w(2) as usize;
                let args: Vec<u32> = f.regs[first..first + aa].to_vec();
                self.invoke(f, (op - 0x74) as u8, w(1) as u32, args)?;
                f.pc += 3;
            }
            0x7b..=0x8f => {
                match op {
                    0x7b => f.regs[a] = (f.regs[b] as i32).wrapping_neg() as u32,
                    0x7c => f.regs[a] = !f.regs[b],
                    0x7d => {
                        let v = (f.rw(b) as i64).wrapping_neg() as u64;
                        f.setw(a, v);
                    }
                    0x7e => {
                        let v = !f.rw(b);
                        f.setw(a, v);
                    }
                    0x7f => f.regs[a] = (-f32::from_bits(f.regs[b])).to_bits(),
                    0x80 => {
                        let v = (-f64::from_bits(f.rw(b))).to_bits();
                        f.setw(a, v);
                    }
                    0x81 => {
                        let v = f.regs[b] as i32 as i64 as u64;
                        f.setw(a, v);
                    }
                    0x82 => f.regs[a] = (f.regs[b] as i32 as f32).to_bits(),
                    0x83 => {
                        let v = (f.regs[b] as i32 as f64).to_bits();
                        f.setw(a, v);
                    }
                    0x84 => f.regs[a] = f.rw(b) as u32,
                    0x85 => f.regs[a] = (f.rw(b) as i64 as f32).to_bits(),
                    0x86 => {
                        let v = (f.rw(b) as i64 as f64).to_bits();
                        f.setw(a, v);
                    }
                    0x87 => f.regs[a] = f32::from_bits(f.regs[b]) as i32 as u32,
                    0x88 => {
                        let v = f32::from_bits(f.regs[b]) as i64 as u64;
                        f.setw(a, v);
                    }
                    0x89 => {
                        let v = (f32::from_bits(f.regs[b]) as f64).to_bits();
                        f.setw(a, v);
                    }
                    0x8a => f.regs[a] = f64::from_bits(f.rw(b)) as i32 as u32,
                    0x8b => {
                        let v = f64::from_bits(f.rw(b)) as i64 as u64;
                        f.setw(a, v);
                    }
                    0x8c => f.regs[a] = (f64::from_bits(f.rw(b)) as f32).to_bits(),
                    0x8d => f.regs[a] = f.regs[b] as u8 as i8 as i32 as u32,
                    0x8e => f.regs[a] = f.regs[b] as u16 as u32,
                    _ => f.regs[a] = f.regs[b] as u16 as i16 as i32 as u32,
                }
                f.pc += 1;
            }
            0x90..=0xaf => {
                let (bb, cc) = ((w(1) & 0xff) as usize, (w(1) >> 8) as usize);
                self.binop(f, op - 0x90, aa, bb, cc)?;
                f.pc += 2;
            }
            0xb0..=0xcf => {
                self.binop(f, op - 0xb0, a, a, b)?;
                f.pc += 1;
            }
            0xd0..=0xd7 => {
                let lit = w(1) as i16 as i32;
                let k = [0, 11, 2, 3, 4, 5, 6, 7][(op - 0xd0) as usize];
                let v = self.int_op(k, f.regs[b] as i32, lit)?;
                f.regs[a] = v as u32;
                f.pc += 2;
            }
            0xd8..=0xe2 => {
                let bb = (w(1) & 0xff) as usize;
                let lit = (w(1) >> 8) as u8 as i8 as i32;
                let k = [0, 11, 2, 3, 4, 5, 6, 7, 8, 9, 10][(op - 0xd8) as usize];
                let v = self.int_op(k, f.regs[bb] as i32, lit)?;
                f.regs[aa] = v as u32;
                f.pc += 2;
            }
            0xfa..=0xfd => {
                return Err(self.throw_new("Ljava/lang/UnsupportedOperationException;", "invoke-polymorphic/custom is not supported"));
            }
            0xfe | 0xff => {
                f.regs[aa] = 0;
                f.pc += 2;
            }
            _ => return Err(Flow::Fatal(format!("illegal opcode {op:#04x} in {}->{}", f.method.class, f.method.key))),
        }
        Ok(None)
    }

    /// Java `String.valueOf(Object)`.
    pub fn str_of(&mut self, r: u32) -> VmResult<String> {
        if r == 0 {
            return Ok("null".into());
        }
        if let Some(s) = self.heap.str(r) {
            return Ok(s.to_string());
        }
        let v = self.call_virtual(r, "toString()Ljava/lang/String;", &[])? as u32;
        Ok(self.heap.str(v).map(|s| s.to_string()).unwrap_or_else(|| "null".into()))
    }

    pub fn jequals(&mut self, a: u32, b: u32) -> VmResult<bool> {
        if a == b {
            return Ok(true);
        }
        if a == 0 || b == 0 {
            return Ok(false);
        }
        Ok(self.call_virtual(a, "equals(Ljava/lang/Object;)Z", &[b])? != 0)
    }

    pub fn jhash(&mut self, a: u32) -> VmResult<i32> {
        if a == 0 {
            return Ok(0);
        }
        Ok(self.call_virtual(a, "hashCode()I", &[])? as i32)
    }
}

fn fcmp(x: f64, y: f64, nan_is_greater: bool) -> i32 {
    if x > y {
        1
    } else if x == y {
        0
    } else if x < y {
        -1
    } else if nan_is_greater {
        1
    } else {
        -1
    }
}

fn cond(k: u16, x: i32, y: i32) -> bool {
    match k {
        0 => x == y,
        1 => x != y,
        2 => x < y,
        3 => x >= y,
        4 => x > y,
        _ => x <= y,
    }
}

pub fn pretty_class(desc: &str) -> String {
    desc.trim_start_matches('L').trim_end_matches(';').replace('/', ".")
}
