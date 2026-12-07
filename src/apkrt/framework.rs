//! Android framework state and HLE: activities, intents, bundles, toasts,
//! logcat, handlers/timers, resources, shared preferences, dialogs.

use std::collections::{BTreeSet, HashMap};
use std::io::{Cursor, Read};
use std::rc::Rc;

use super::arsc::ResTable;
use super::heap::{IntentData, Native};
use super::native::{java_float, new_box, opt_str, s, BoxKind};
use super::views::{self, ViewKind};
use super::vm::{NativeCall, Vm, VmResult, pretty_class};
use super::{jutil, widgets};

pub struct XmlEv {
    kind: u8,
    name: String,
    attrs: Vec<(String, String)>,
}

pub struct XmlPull {
    events: Vec<XmlEv>,
    pos: isize,
}

pub struct ActivityRec {
    pub obj: u32,
    pub class: Rc<str>,
    pub intent: u32,
    pub content: u32,
    pub title: String,
    pub finishing: bool,
    pub request_code: i32,
    pub caller: u32,
    pub result_code: i32,
    pub result_data: u32,
}

pub enum Pending {
    Start { intent: u32, request: i32, from: u32 },
    Finish(u32),
}

#[derive(Clone)]
pub struct Timer {
    pub due: f64,
    pub seq: u64,
    pub target: u32,
    pub key: Rc<str>,
    pub arg: u32,
    pub owner: u32,
    pub period: f64,
}

#[derive(Clone, Debug)]
pub enum PrefVal {
    I(i32),
    L(i64),
    F(f32),
    B(bool),
    S(String),
}

#[derive(Clone, Default)]
pub struct Dialog {
    pub obj: u32,
    pub title: String,
    pub message: String,
    pub buttons: Vec<(i32, String, u32)>,
    pub items: Vec<String>,
    pub items_listener: u32,
    pub view: u32,
}

#[derive(Default)]
pub struct FwState {
    pub apk: Rc<Vec<u8>>,
    pub res: ResTable,
    pub package: String,
    pub app_label: String,
    pub activity_labels: HashMap<String, String>,
    pub logs: Vec<String>,
    pub new_logs: Vec<String>,
    pub toasts: Vec<String>,
    pub open_urls: Vec<String>,
    pub unsupported: BTreeSet<String>,
    pub activities: Vec<ActivityRec>,
    pub pending: Vec<Pending>,
    pub timers: Vec<Timer>,
    pub timer_seq: u64,
    pub now_ms: f64,
    pub wall_ms: f64,
    pub prefs: HashMap<String, Vec<(String, PrefVal)>>,
    pub prefs_dirty: bool,
    pub dialogs: Vec<Dialog>,
    pub ui_dirty: bool,
    pub app_obj: u32,
    pub uncaught: u32,
    pub resources_obj: u32,
    pub inflater_obj: u32,
    pub main_thread: u32,
    pub exit_requested: bool,
    pub box_cache: HashMap<(u8, u64), u32>,
    pub rng_seed: u64,
    pub rng_counter: u64,
    pub stdout_buf: String,
    pub adapters: Vec<(u32, u32)>,
    pub live_data: Vec<(u32, u32)>,
    pub view_models: Vec<(u32, Rc<str>, u32)>,
    pub frag_ops: Vec<(u32, Vec<(u8, i32, u32)>)>,
    pub xml_parsers: Vec<(u32, XmlPull)>,
    pub launch_note: Option<String>,
    pub compose_noted: bool,
    pub compose_parent: u32,
    pub compose_activity: u32,
    pub compose_empty: u32,
    pub compose_composer: u32,
    pub compose_screen: u32,
    pub compose_pane: u32,
    pub compose_bar: u32,
    pub compose_tab: u32,
    pub compose_depth: u32,
    pub compose_nodes: u32,
    pub compose_errors: u32,
    /// Series, chapter, and sign-in pages pushed over the current tab.
    pub atsu_stack: Vec<Rc<str>>,
    pub atsu_inputs: u32,
    /// Login answer that still needs an authenticator code.
    pub atsu_ticket: String,
    /// Name from a successful login, empty when signed out.
    pub atsu_user: String,
    pub atsu_note: u32,
}

impl FwState {
    pub fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        let mut zip = zip::ZipArchive::new(Cursor::new(&self.apk[..])).ok()?;
        let mut f = zip.by_name(path).ok()?;
        let mut out = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut out).ok()?;
        Some(out)
    }

    /// Zip paths under `prefix`, as a JSON array. Used to host `assets/public` in the WebView.
    pub fn list_files(&self, prefix: &str) -> String {
        let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(&self.apk[..])) else {
            return "[]".into();
        };
        let mut names = Vec::new();
        for i in 0..zip.len() {
            let Ok(file) = zip.by_index(i) else { continue };
            let name = file.name();
            if name.starts_with(prefix) && !name.ends_with('/') {
                names.push(name.to_string());
            }
        }
        let mut out = String::from("[");
        for (i, name) in names.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push('"');
            for ch in name.chars() {
                if ch == '\\' || ch == '"' {
                    out.push('\\');
                }
                out.push(ch);
            }
            out.push('"');
        }
        out.push(']');
        out
    }

    pub fn log(&mut self, level: char, tag: &str, msg: &str) {
        for line in msg.split('\n') {
            let l = format!("{level}/{tag}: {line}");
            if self.logs.len() > 4000 {
                self.logs.drain(..1000);
            }
            self.logs.push(l.clone());
            self.new_logs.push(l);
        }
    }

    pub fn post(&mut self, target: u32, delay: f64, owner: u32, key: &str) {
        self.post_full(target, delay, owner, key, 0, 0.0);
    }

    pub fn post_full(&mut self, target: u32, delay: f64, owner: u32, key: &str, arg: u32, period: f64) {
        self.timer_seq += 1;
        self.timers.push(Timer {
            due: self.now_ms + delay.max(0.0),
            seq: self.timer_seq,
            target,
            key: Rc::from(key),
            arg,
            owner,
            period,
        });
    }

    pub fn activity_index(&self, obj: u32) -> Option<usize> {
        self.activities.iter().position(|a| a.obj == obj)
    }

    pub fn top_activity(&self) -> u32 {
        self.activities.iter().rev().find(|a| !a.finishing).map(|a| a.obj).unwrap_or(0)
    }

    fn rec_for(&self, obj: u32) -> Option<usize> {
        self.activity_index(obj).or_else(|| if self.activities.is_empty() { None } else { Some(self.activities.len() - 1) })
    }
}

const ANDROID_STRINGS: &[(u32, &str)] = &[
    (0x0104_0000, "Cancel"),
    (0x0104_0001, "Copy"),
    (0x0104_0009, "No"),
    (0x0104_000a, "OK"),
    (0x0104_0013, "Yes"),
    (0x0104_0014, "Unknown"),
];

const ANDROID_COLORS: &[(u32, u32)] = &[
    (0x0106_000b, 0xffff_ffff),
    (0x0106_000c, 0xff00_0000),
    (0x0106_000d, 0x0000_0000),
    (0x0106_0012, 0xff33_b5e5),
    (0x0106_0014, 0xff99_cc00),
    (0x0106_0016, 0xffff_4444),
    (0x0106_0018, 0xffff_bb33),
    (0x0106_0019, 0xff00_ddff),
    (0x0106_0000, 0xff80_8080),
    (0x0106_0001, 0xffff_ffff),
];

pub fn res_string(vm: &Vm, id: u32) -> Option<String> {
    vm.fw.res.string(id).or_else(|| ANDROID_STRINGS.iter().find(|(i, _)| *i == id).map(|(_, t)| (*t).to_string()))
}

pub fn res_color(vm: &Vm, id: u32) -> u32 {
    if let Some(c) = vm.fw.res.color(id) {
        return c;
    }
    if let Some((_, c)) = ANDROID_COLORS.iter().find(|(i, _)| *i == id) {
        return *c;
    }
    views::resolve_paint(&vm.fw, super::binxml::TYPE_REFERENCE, id, 0).color.unwrap_or(0xff00_0000)
}

fn not_found(vm: &mut Vm, id: u32) -> super::vm::Flow {
    vm.throw_new("Landroid/content/res/Resources$NotFoundException;", &format!("String resource ID #0x{id:x}"))
}

pub fn get_string(vm: &mut Vm, id: u32, fmt_args: u32) -> VmResult<u64> {
    let Some(t) = res_string(vm, id) else { return Err(not_found(vm, id)) };
    let t = if fmt_args != 0 {
        let items: Vec<u32> = vm.heap.array(fmt_args).map(|a| a.iter().map(|v| *v as u32).collect()).unwrap_or_default();
        jutil::java_format(vm, &t, &items)?
    } else {
        t
    };
    Ok(s(vm, &t))
}

fn content_root(vm: &mut Vm, this: u32) -> u32 {
    match vm.fw.rec_for(this) {
        Some(i) => vm.fw.activities[i].content,
        None => 0,
    }
}

pub fn set_content(vm: &mut Vm, this: u32, view: u32) {
    let frame = views::new_view(vm, "Landroid/widget/FrameLayout;");
    if let Some(n) = vm.heap.view_mut(frame) {
        n.id = 0x0102_0002;
        n.width = views::MATCH;
        n.height = views::MATCH;
    }
    if view != 0 {
        if let Some(n) = vm.heap.view_mut(view) {
            if n.width == views::WRAP && matches!(n.kind, ViewKind::Linear | ViewKind::Frame | ViewKind::Relative | ViewKind::Constraint | ViewKind::Scroll) {
                n.width = views::MATCH;
            }
        }
        views::add_child(vm, frame, view);
    }
    if let Some(i) = vm.fw.rec_for(this) {
        vm.fw.activities[i].content = frame;
    }
    vm.fw.ui_dirty = true;
}

pub fn new_intent(vm: &mut Vm, class: &str) -> u32 {
    let c = vm.heap.intern_class(class);
    vm.heap.alloc(c, Native::Intent(Box::new(IntentData::default())))
}

fn intent_data(vm: &mut Vm, r: u32) -> Option<&mut IntentData> {
    match &mut vm.heap.get_mut(r)?.native {
        Native::Intent(d) => Some(d),
        _ => None,
    }
}

fn extra_get(vm: &Vm, r: u32, key: &str) -> Option<(u8, u64)> {
    match &vm.heap.get(r)?.native {
        Native::Intent(d) => d.extras.iter().rev().find(|e| e.0 == key).map(|e| (e.1, e.2)),
        _ => None,
    }
}

fn extra_put(vm: &mut Vm, r: u32, key: String, tag: u8, v: u64) {
    if let Some(d) = intent_data(vm, r) {
        d.extras.retain(|e| e.0 != key);
        d.extras.push((key, tag, v));
    }
}

/// Typed read of an extra with Java's default-value semantics.
fn extra_typed(vm: &mut Vm, r: u32, key: &str, want: u8, default: u64) -> u64 {
    match extra_get(vm, r, key) {
        Some((tag, v)) if tag == want => v,
        Some((b'I', v)) if want == b'J' => v as u32 as i32 as i64 as u64,
        Some((b'J', v)) if want == b'I' => v as i64 as i32 as u32 as u64,
        Some((b'L', v)) if want == b'L' => v,
        Some((_, v)) if want == b'L' => v,
        _ => default,
    }
}

fn bundle_like_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    let n = &*c.name;
    let k = &*c.key;
    let key_arg = |vm: &mut Vm| -> String { opt_str(vm, c.obj(0)).unwrap_or_default() };
    if n.starts_with("put") && c.param_count() == 2 && n != "putExtras" && n != "putAll" {
        let key = key_arg(vm);
        let tag = c.param_char(1);
        let v = match tag {
            b'J' | b'D' => c.long(1) as u64,
            b'L' => c.obj(1) as u64,
            _ => c.int(1) as u32 as u64,
        };
        let tag = if tag == b'L' && c.param_types().get(1).is_some_and(|t| t.starts_with('[')) { b'[' } else { tag };
        extra_put(vm, this, key, tag, v);
        return Ok(Some(if k.ends_with(")V") { 0 } else { this as u64 }));
    }
    let r = match n {
        "getIntExtra" | "getInt" | "getShort" | "getByte" | "getChar" | "getShortExtra" | "getByteExtra" | "getCharExtra" => {
            let key = key_arg(vm);
            let d = if c.param_count() > 1 { c.int(1) as u32 as u64 } else { 0 };
            extra_typed(vm, this, &key, b'I', d)
        }
        "getLongExtra" | "getLong" => {
            let key = key_arg(vm);
            let d = if c.param_count() > 1 { c.long(1) as u64 } else { 0 };
            extra_typed(vm, this, &key, b'J', d)
        }
        "getBooleanExtra" | "getBoolean" => {
            let key = key_arg(vm);
            let d = if c.param_count() > 1 { c.int(1) as u32 as u64 } else { 0 };
            extra_typed(vm, this, &key, b'Z', d)
        }
        "getFloatExtra" | "getFloat" => {
            let key = key_arg(vm);
            let d = if c.param_count() > 1 { c.int(1) as u32 as u64 } else { 0 };
            extra_typed(vm, this, &key, b'F', d)
        }
        "getDoubleExtra" | "getDouble" => {
            let key = key_arg(vm);
            let d = if c.param_count() > 1 { c.long(1) as u64 } else { 0 };
            extra_typed(vm, this, &key, b'D', d)
        }
        "getStringExtra" | "getString" | "getCharSequenceExtra" | "getCharSequence" | "getSerializableExtra" | "getSerializable"
        | "getParcelableExtra" | "getParcelable" | "getStringArrayListExtra" | "getStringArrayList" | "getIntArrayExtra" | "getIntArray"
        | "getStringArrayExtra" | "getStringArray" | "getIntegerArrayListExtra" | "getIntegerArrayList" | "getBundleExtra" | "getBundle"
        | "getParcelableArrayListExtra" | "getParcelableArrayList" => {
            let key = key_arg(vm);
            let d = if c.param_count() > 1 && c.param_char(1) == b'L' && !c.param_types()[1].starts_with("Ljava/lang/Class") { c.obj(1) as u64 } else { 0 };
            let v = extra_typed(vm, this, &key, b'L', 0);
            if v == 0 { d } else { v }
        }
        "get" => {
            let key = key_arg(vm);
            match extra_get(vm, this, &key) {
                Some((b'L', v)) | Some((b'[', v)) => v,
                Some((tag, v)) => {
                    let kind = match tag {
                        b'J' => BoxKind::Long,
                        b'Z' => BoxKind::Bool,
                        b'F' => BoxKind::Float,
                        b'D' => BoxKind::Double,
                        b'C' => BoxKind::Char,
                        _ => BoxKind::Int,
                    };
                    new_box(vm, kind, v) as u64
                }
                None => 0,
            }
        }
        "hasExtra" | "containsKey" => {
            let key = key_arg(vm);
            extra_get(vm, this, &key).is_some() as u64
        }
        "remove" | "removeExtra" => {
            let key = key_arg(vm);
            if let Some(d) = intent_data(vm, this) {
                d.extras.retain(|e| e.0 != key);
            }
            0
        }
        "isEmpty" => matches!(vm.heap.get(this).map(|o| &o.native), Some(Native::Intent(d)) if d.extras.is_empty()) as u64,
        "size" => match vm.heap.get(this).map(|o| &o.native) {
            Some(Native::Intent(d)) => d.extras.len() as u64,
            _ => 0,
        },
        "clear" => {
            if let Some(d) = intent_data(vm, this) {
                d.extras.clear();
            }
            0
        }
        "keySet" => {
            let keys: Vec<String> = match vm.heap.get(this).map(|o| &o.native) {
                Some(Native::Intent(d)) => d.extras.iter().map(|e| e.0.clone()).collect(),
                _ => Vec::new(),
            };
            let refs: Vec<u32> = keys.iter().map(|k| s(vm, k) as u32).collect();
            jutil::new_list(vm, "Ljava/util/LinkedHashSet;", refs) as u64
        }
        "getExtras" => {
            let extras = match vm.heap.get(this).map(|o| &o.native) {
                Some(Native::Intent(d)) => d.extras.clone(),
                _ => Vec::new(),
            };
            if extras.is_empty() {
                0
            } else {
                let b = new_intent(vm, "Landroid/os/Bundle;");
                if let Some(d) = intent_data(vm, b) {
                    d.extras = extras;
                }
                b as u64
            }
        }
        "putExtras" | "putAll" | "replaceExtras" => {
            let src = c.obj(0);
            let extras = match vm.heap.get(src).map(|o| &o.native) {
                Some(Native::Intent(d)) => d.extras.clone(),
                _ => Vec::new(),
            };
            if let Some(d) = intent_data(vm, this) {
                for e in extras {
                    d.extras.retain(|x| x.0 != e.0);
                    d.extras.push(e);
                }
            }
            if k.ends_with(")V") { 0 } else { this as u64 }
        }
        "setClass" | "setClassName" | "setComponent" => {
            let target = match c.param_types().last().copied() {
                Some("Ljava/lang/Class;") => match vm.heap.get(c.obj(1)).map(|o| &o.native) {
                    Some(Native::Class(n)) => Some(n.clone()),
                    _ => None,
                },
                Some("Ljava/lang/String;") => {
                    let name = vm.str_of(c.obj(c.param_count() - 1))?;
                    Some(Rc::from(format!("L{};", name.replace('.', "/"))))
                }
                _ => None,
            };
            if let Some(d) = intent_data(vm, this) {
                d.target = target;
            }
            this as u64
        }
        "setAction" => {
            let a = opt_str(vm, c.obj(0));
            if let Some(d) = intent_data(vm, this) {
                d.action = a;
            }
            this as u64
        }
        "getAction" => {
            let a = match vm.heap.get(this).map(|o| &o.native) {
                Some(Native::Intent(d)) => d.action.clone(),
                _ => None,
            };
            match a {
                Some(a) => s(vm, &a),
                None => 0,
            }
        }
        "setData" | "setDataAndType" => {
            let u = if c.obj(0) != 0 { Some(vm.str_of(c.obj(0))?) } else { None };
            if let Some(d) = intent_data(vm, this) {
                d.data = u;
            }
            this as u64
        }
        "getData" => {
            let u = match vm.heap.get(this).map(|o| &o.native) {
                Some(Native::Intent(d)) => d.data.clone(),
                _ => None,
            };
            match u {
                Some(u) => new_uri(vm, &u) as u64,
                None => 0,
            }
        }
        "getDataString" => {
            let u = match vm.heap.get(this).map(|o| &o.native) {
                Some(Native::Intent(d)) => d.data.clone(),
                _ => None,
            };
            match u {
                Some(u) => s(vm, &u),
                None => 0,
            }
        }
        "addFlags" | "setFlags" | "setType" | "addCategory" | "setPackage" => this as u64,
        "resolveActivity" => vm.heap.new_obj("Landroid/content/ComponentName;") as u64,
        "toString" => {
            let t = format!("{}{{}}", pretty_class(&vm.heap.class_of(this).unwrap_or_else(|| Rc::from("Landroid/os/Bundle;"))));
            s(vm, &t)
        }
        _ => return Ok(None),
    };
    Ok(Some(r))
}

pub fn new_uri(vm: &mut Vm, text: &str) -> u32 {
    let o = vm.heap.new_obj("Landroid/net/Uri;");
    let sv = s(vm, text);
    vm.heap.set_field(o, Rc::from("$s"), sv);
    o
}

fn prefs_call(vm: &mut Vm, c: &NativeCall, file: String) -> VmResult<Option<u64>> {
    let this = c.this();
    let n = &*c.name;
    let key = opt_str(vm, c.obj(0)).unwrap_or_default();
    let get = |vm: &Vm| vm.fw.prefs.get(&file).and_then(|p| p.iter().find(|e| e.0 == key).map(|e| e.1.clone()));
    let put = |vm: &mut Vm, v: PrefVal| {
        let p = vm.fw.prefs.entry(file.clone()).or_default();
        p.retain(|e| e.0 != key);
        p.push((key.clone(), v));
        vm.fw.prefs_dirty = true;
    };
    Ok(Some(match n {
        "getInt" => match get(vm) {
            Some(PrefVal::I(v)) => v as u32 as u64,
            _ => c.int(1) as u32 as u64,
        },
        "getLong" => match get(vm) {
            Some(PrefVal::L(v)) => v as u64,
            Some(PrefVal::I(v)) => v as i64 as u64,
            _ => c.long(1) as u64,
        },
        "getFloat" => match get(vm) {
            Some(PrefVal::F(v)) => v.to_bits() as u64,
            _ => c.int(1) as u32 as u64,
        },
        "getBoolean" => match get(vm) {
            Some(PrefVal::B(v)) => v as u64,
            _ => c.int(1) as u32 as u64,
        },
        "getString" => match get(vm) {
            Some(PrefVal::S(v)) => s(vm, &v),
            _ => c.obj(1) as u64,
        },
        "contains" => get(vm).is_some() as u64,
        "edit" => {
            let cl = vm.heap.intern_class("Landroid/content/SharedPreferences$Editor;");
            vm.heap.alloc(cl, Native::Prefs(file.clone())) as u64
        }
        "putInt" => {
            put(vm, PrefVal::I(c.int(1)));
            this as u64
        }
        "putLong" => {
            put(vm, PrefVal::L(c.long(1)));
            this as u64
        }
        "putFloat" => {
            put(vm, PrefVal::F(c.float(1)));
            this as u64
        }
        "putBoolean" => {
            put(vm, PrefVal::B(c.int(1) != 0));
            this as u64
        }
        "putString" => {
            match opt_str(vm, c.obj(1)) {
                Some(v) => put(vm, PrefVal::S(v)),
                None => {
                    if let Some(p) = vm.fw.prefs.get_mut(&file) {
                        p.retain(|e| e.0 != key);
                    }
                }
            }
            this as u64
        }
        "remove" => {
            if let Some(p) = vm.fw.prefs.get_mut(&file) {
                p.retain(|e| e.0 != key);
            }
            vm.fw.prefs_dirty = true;
            this as u64
        }
        "clear" => {
            vm.fw.prefs.remove(&file);
            vm.fw.prefs_dirty = true;
            this as u64
        }
        "apply" => 0,
        "commit" => 1,
        "registerOnSharedPreferenceChangeListener" | "unregisterOnSharedPreferenceChangeListener" => 0,
        "getAll" => {
            let entries = vm.fw.prefs.get(&file).cloned().unwrap_or_default();
            let mut pairs = Vec::new();
            for (k, v) in entries {
                let kr = s(vm, &k) as u32;
                let vr = match v {
                    PrefVal::I(x) => new_box(vm, BoxKind::Int, x as u32 as u64),
                    PrefVal::L(x) => new_box(vm, BoxKind::Long, x as u64),
                    PrefVal::F(x) => new_box(vm, BoxKind::Float, x.to_bits() as u64),
                    PrefVal::B(x) => new_box(vm, BoxKind::Bool, x as u64),
                    PrefVal::S(x) => s(vm, &x) as u32,
                };
                pairs.push((kr, vr));
            }
            jutil::new_map(vm, "Ljava/util/HashMap;", pairs) as u64
        }
        _ => return Ok(None),
    }))
}

pub fn prefs_obj(vm: &mut Vm, name: &str) -> u64 {
    let cl = vm.heap.intern_class("Landroid/content/SharedPreferences;");
    vm.heap.alloc(cl, Native::Prefs(name.to_string())) as u64
}

pub fn inflater(vm: &mut Vm) -> u64 {
    if vm.fw.inflater_obj == 0 {
        vm.fw.inflater_obj = vm.heap.new_obj("Landroid/view/LayoutInflater;");
    }
    vm.fw.inflater_obj as u64
}

pub fn resources(vm: &mut Vm) -> u64 {
    if vm.fw.resources_obj == 0 {
        vm.fw.resources_obj = vm.heap.new_obj("Landroid/content/res/Resources;");
    }
    vm.fw.resources_obj as u64
}

fn context_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    let k = &*c.key;
    let n = &*c.name;
    let is_activity = vm.is_assignable(&c.class, "Landroid/app/Activity;");
    let r = match n {
        "<init>" | "attachBaseContext" => 0,
        "onCreate" | "onStart" | "onResume" | "onPause" | "onStop" | "onDestroy" | "onRestart" | "onPostCreate" | "onPostResume"
        | "onSaveInstanceState" | "onRestoreInstanceState" | "onAttachedToWindow" | "onDetachedFromWindow" | "onContentChanged"
        | "onUserInteraction" | "onWindowFocusChanged" | "onConfigurationChanged" | "onNewIntent" | "onActivityResult" | "onLowMemory"
        | "onTrimMemory" | "onTerminate" | "onUserLeaveHint" | "onRequestPermissionsResult" | "onTitleChanged" | "onSupportContentChanged" => 0,
        "onCreateOptionsMenu" | "onPrepareOptionsMenu" | "onOptionsItemSelected" | "onSupportNavigateUp" | "onNavigateUp" | "onKeyDown" | "onKeyUp" | "onTouchEvent" => 0,
        "onBackPressed" | "finish" | "finishAffinity" | "finishAndRemoveTask" | "navigateUpTo" | "supportFinishAfterTransition" | "finishAfterTransition" => {
            vm.fw.pending.push(Pending::Finish(this));
            0
        }
        "isFinishing" | "isDestroyed" => vm.fw.activity_index(this).map(|i| vm.fw.activities[i].finishing).unwrap_or(false) as u64,
        "setContentView" => {
            let view = if c.param_char(0) == b'I' {
                let id = c.int(0) as u32;
                views::inflate(vm, id, 0, false, this)?
            } else {
                c.obj(0)
            };
            set_content(vm, this, view);
            0
        }
        "addContentView" => {
            let root = content_root(vm, this);
            views::add_child(vm, root, c.obj(0));
            0
        }
        "findViewById" | "requireViewById" => {
            let root = content_root(vm, this);
            let v = views::find_by_id(vm, root, c.int(0));
            if v == 0 && n == "requireViewById" {
                return Err(vm.throw_new("Ljava/lang/IllegalArgumentException;", "ID does not reference a View inside this Activity"));
            }
            v as u64
        }
        "getString" => get_string(vm, c.int(0) as u32, if c.param_count() > 1 { c.obj(1) } else { 0 })?,
        "getText" => get_string(vm, c.int(0) as u32, 0)?,
        "getResources" => resources(vm),
        "getColor" => res_color(vm, c.int(0) as u32) as u64,
        "getApplicationContext" | "getBaseContext" | "getApplication" | "getContext" | "getActivity" | "getOuterContext" => {
            if n == "getApplication" || n == "getApplicationContext" {
                if vm.fw.app_obj != 0 { vm.fw.app_obj as u64 } else { this as u64 }
            } else {
                this as u64
            }
        }
        "getIntent" => match vm.fw.activity_index(this) {
            Some(i) => {
                if vm.fw.activities[i].intent == 0 {
                    let it = new_intent(vm, "Landroid/content/Intent;");
                    vm.fw.activities[i].intent = it;
                }
                vm.fw.activities[i].intent as u64
            }
            None => new_intent(vm, "Landroid/content/Intent;") as u64,
        },
        "setIntent" => {
            if let Some(i) = vm.fw.activity_index(this) {
                vm.fw.activities[i].intent = c.obj(0);
            }
            0
        }
        "startActivity" | "startActivityForResult" | "startActivityIfNeeded" => {
            let request = if n == "startActivityForResult" { c.int(1) } else { -1 };
            vm.fw.pending.push(Pending::Start { intent: c.obj(0), request, from: this });
            (k.ends_with(")Z")) as u64
        }
        "setResult" => {
            if let Some(i) = vm.fw.activity_index(this) {
                vm.fw.activities[i].result_code = c.int(0);
                vm.fw.activities[i].result_data = if c.param_count() > 1 { c.obj(1) } else { 0 };
            }
            0
        }
        "setTitle" => {
            let t = if c.param_char(0) == b'I' { res_string(vm, c.int(0) as u32).unwrap_or_default() } else { vm.str_of(c.obj(0))? };
            if let Some(i) = vm.fw.rec_for(this) {
                vm.fw.activities[i].title = t;
            }
            vm.fw.ui_dirty = true;
            0
        }
        "getTitle" => {
            let t = vm.fw.rec_for(this).map(|i| vm.fw.activities[i].title.clone()).unwrap_or_default();
            s(vm, &t)
        }
        "runOnUiThread" => {
            vm.call_virtual(c.obj(0), "run()V", &[])?;
            0
        }
        "getSharedPreferences" => {
            let name = vm.str_of(c.obj(0))?;
            prefs_obj(vm, &name)
        }
        "getPreferences" => {
            let cl = pretty_class(&c.class);
            prefs_obj(vm, &cl)
        }
        "getLayoutInflater" => inflater(vm),
        "getAssets" => vm.heap.new_obj("Landroid/content/res/AssetManager;") as u64,
        "getSystemService" => {
            let name = if c.param_types().first() == Some(&"Ljava/lang/Class;") {
                match vm.heap.get(c.obj(0)).map(|o| &o.native) {
                    Some(Native::Class(n)) => pretty_class(n),
                    _ => String::new(),
                }
            } else if c.param_char(0) == b'L' {
                vm.str_of(c.obj(0))?
            } else {
                String::new()
            };
            service_object(vm, &name)
        }
        "getPackageName" | "getOpPackageName" => {
            let p = vm.fw.package.clone();
            s(vm, &p)
        }
        "getLocalClassName" => {
            let cl = pretty_class(&vm.heap.class_of(this).unwrap_or_else(|| Rc::from("")));
            let p = vm.fw.package.clone();
            let t = cl.strip_prefix(&format!("{p}.")).unwrap_or(&cl).to_string();
            s(vm, &t)
        }
        "getMainLooper" => vm.heap.new_obj("Landroid/os/Looper;") as u64,
        "getSupportFragmentManager" | "getFragmentManager" | "getChildFragmentManager" | "getParentFragmentManager" => {
            let fm = vm.heap.new_obj("Landroidx/fragment/app/FragmentManager;");
            vm.heap.set_field(fm, Rc::from("$host"), this as u64);
            fm as u64
        }
        "setSupportActionBar" | "setActionBar" => {
            if c.obj(0) != 0 {
                let t = vm.heap.view(c.obj(0)).map(|n| n.text.clone()).unwrap_or_default();
                if let (Some(i), false) = (vm.fw.rec_for(this), t.is_empty()) {
                    vm.fw.activities[i].title = t;
                }
            }
            0
        }
        "getSupportActionBar" | "getActionBar" => {
            let ab = vm.heap.new_obj("Landroid/app/ActionBar;");
            vm.heap.set_field(ab, Rc::from("$act"), this as u64);
            ab as u64
        }
        "checkSelfPermission" | "checkCallingOrSelfPermission" | "checkPermission" => 0,
        "shouldShowRequestPermissionRationale" => 0,
        "requestPermissions" => 0,
        "getFilesDir" | "getCacheDir" | "getExternalFilesDir" | "getDataDir" | "getNoBackupFilesDir" => {
            let f = vm.heap.new_obj("Ljava/io/File;");
            let p = s(vm, "/data/data/app/files");
            vm.heap.set_field(f, Rc::from("$s"), p);
            f as u64
        }
        "getTheme" => vm.heap.new_obj("Landroid/content/res/Resources$Theme;") as u64,
        "getWindow" => {
            let w = vm.heap.new_obj("Landroid/view/Window;");
            vm.heap.set_field(w, Rc::from("$act"), this as u64);
            w as u64
        }
        "getWindowManager" => vm.heap.new_obj("Landroid/view/WindowManager;") as u64,
        "getPackageManager" => vm.heap.new_obj("Landroid/content/pm/PackageManager;") as u64,
        "getApplicationInfo" => {
            let info = vm.heap.new_obj("Landroid/content/pm/ApplicationInfo;");
            let pkg = vm.fw.package.clone();
            let ps = s(vm, &pkg);
            vm.heap.set_field(info, Rc::from("packageName"), ps);
            let bundle = vm.heap.intern_class("Landroid/os/Bundle;");
            let md = vm.heap.alloc(bundle, Native::Intent(Box::new(IntentData::default())));
            vm.heap.set_field(info, Rc::from("metaData"), md as u64);
            info as u64
        },
        "getContentResolver" => vm.heap.new_obj("Landroid/content/ContentResolver;") as u64,
        "getLifecycle" => vm.heap.new_obj("Landroidx/lifecycle/Lifecycle;") as u64,
        "getViewModelStore" => vm.heap.new_obj("Landroidx/lifecycle/ViewModelStore;") as u64,
        "getOnBackPressedDispatcher" => vm.heap.new_obj("Landroidx/activity/OnBackPressedDispatcher;") as u64,
        "registerForActivityResult" => vm.heap.new_obj("Landroidx/activity/result/ActivityResultLauncher;") as u64,
        "recreate" | "invalidateOptionsMenu" | "supportInvalidateOptionsMenu" | "overridePendingTransition" | "setRequestedOrientation"
        | "setTheme" | "enableEdgeToEdge" | "setVolumeControlStream" | "registerReceiver" | "unregisterReceiver" | "sendBroadcast" => 0,
        "startService" | "stopService" | "bindService" | "unbindService" => 0,
        "getCurrentFocus" => 0,
        _ => return Ok(None),
    };
    let _ = is_activity;
    Ok(Some(r))
}

fn resources_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let id = c.int(0) as u32;
    Ok(Some(match &*c.name {
        "getString" => get_string(vm, id, if c.param_count() > 1 { c.obj(1) } else { 0 })?,
        "getText" | "getQuantityString" => {
            let rid = id;
            get_string(vm, rid, 0)?
        }
        "getColor" => res_color(vm, id) as u64,
        "getDimension" | "getDimensionPixelSize" | "getDimensionPixelOffset" => {
            let v = vm.fw.res.dimen_dp(id).unwrap_or(0.0);
            if &*c.name == "getDimension" { v.to_bits() as u64 } else { v.round() as i32 as u32 as u64 }
        }
        "getInteger" => vm.fw.res.simple(id).map(|v| v.data as u64).unwrap_or(0),
        "getBoolean" => vm.fw.res.simple(id).map(|v| (v.data != 0) as u64).unwrap_or(0),
        "getStringArray" | "getTextArray" => {
            let items = vm.fw.res.string_array(id);
            let refs: Vec<u64> = items.iter().map(|t| s(vm, t)).collect();
            vm.heap.new_array("[Ljava/lang/String;", refs) as u64
        }
        "getIntArray" => {
            let items = vm.fw.res.string_array(id);
            let vals: Vec<u64> = items.iter().map(|t| t.parse::<i32>().unwrap_or(0) as u32 as u64).collect();
            vm.heap.new_array("[I", vals) as u64
        }
        "getXml" => xml_parser(vm, id) as u64,
        "getDisplayMetrics" => {
            let dm = vm.heap.new_obj("Landroid/util/DisplayMetrics;");
            for (k, v) in [("density", 1.0f32.to_bits() as u64), ("scaledDensity", 1.0f32.to_bits() as u64), ("widthPixels", 360), ("heightPixels", 740), ("densityDpi", 160)] {
                vm.heap.set_field(dm, Rc::from(k), v);
            }
            dm as u64
        }
        "getConfiguration" => {
            let cfg = vm.heap.new_obj("Landroid/content/res/Configuration;");
            for (k, v) in [("orientation", 1u64), ("screenWidthDp", 360), ("screenHeightDp", 740), ("uiMode", 0x11), ("densityDpi", 160)] {
                vm.heap.set_field(cfg, Rc::from(k), v);
            }
            cfg as u64
        }
        "getIdentifier" => {
            let name = vm.str_of(c.obj(0))?;
            let ty = vm.str_of(c.obj(1))?;
            vm.fw.res.id_of(&ty, &name).unwrap_or(0) as u64
        }
        "getResourceEntryName" | "getResourceName" => {
            let t = vm.fw.res.name_of(id).map(|(_, k)| k.to_string()).unwrap_or_default();
            s(vm, &t)
        }
        "getDrawable" | "getColorStateList" => {
            let d = vm.heap.new_obj("Landroid/graphics/drawable/Drawable;");
            vm.heap.set_field(d, Rc::from("$res"), id as u64);
            d as u64
        }
        _ => return Ok(None),
    }))
}

fn dialog_builder_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    let text_arg = |vm: &mut Vm, i: usize| -> VmResult<u64> {
        if c.param_char(i) == b'I' {
            let t = res_string(vm, c.int(i) as u32).unwrap_or_default();
            Ok(s(vm, &t))
        } else {
            Ok(c.obj(i) as u64)
        }
    };
    let set = |vm: &mut Vm, k: &str, v: u64| vm.heap.set_field(this, Rc::from(k), v);
    Ok(Some(match &*c.name {
        "<init>" => 0,
        "setTitle" => {
            let t = text_arg(vm, 0)?;
            set(vm, "$title", t);
            this as u64
        }
        "setMessage" => {
            let t = text_arg(vm, 0)?;
            set(vm, "$msg", t);
            this as u64
        }
        "setPositiveButton" | "setNegativeButton" | "setNeutralButton" => {
            let t = text_arg(vm, 0)?;
            let tag = match &*c.name {
                "setPositiveButton" => "$pos",
                "setNegativeButton" => "$neg",
                _ => "$neu",
            };
            set(vm, tag, t);
            set(vm, &format!("{tag}l"), c.obj(1) as u64);
            this as u64
        }
        "setItems" | "setSingleChoiceItems" => {
            let arr = if c.param_char(0) == b'I' {
                let items = vm.fw.res.string_array(c.int(0) as u32);
                let refs: Vec<u64> = items.iter().map(|t| s(vm, t)).collect();
                vm.heap.new_array("[Ljava/lang/String;", refs) as u64
            } else {
                c.obj(0) as u64
            };
            set(vm, "$items", arr);
            set(vm, "$itemsl", c.obj(c.param_count() - 1) as u64);
            this as u64
        }
        "setView" => {
            let v = if c.param_char(0) == b'I' { views::inflate(vm, c.int(0) as u32, 0, false, vm.fw.top_activity())? as u64 } else { c.obj(0) as u64 };
            set(vm, "$view", v);
            this as u64
        }
        "setCancelable" | "setIcon" | "setOnCancelListener" | "setOnDismissListener" | "setCustomTitle" => this as u64,
        "create" | "show" => {
            let d = vm.heap.new_obj("Landroid/app/AlertDialog;");
            let fields = vm.heap.get(this).map(|o| o.fields.clone()).unwrap_or_default();
            if let Some(o) = vm.heap.get_mut(d) {
                o.fields = fields;
            }
            if &*c.name == "show" {
                show_dialog(vm, d)?;
            }
            d as u64
        }
        _ => return Ok(None),
    }))
}

pub fn show_dialog(vm: &mut Vm, d: u32) -> VmResult<()> {
    let f = |vm: &Vm, k: &str| vm.heap.field(d, k) as u32;
    let title = opt_str(vm, f(vm, "$title")).map(Ok).unwrap_or_else(|| if f(vm, "$title") != 0 { vm.str_of(f(vm, "$title")) } else { Ok(String::new()) })?;
    let message = if f(vm, "$msg") != 0 { vm.str_of(f(vm, "$msg"))? } else { String::new() };
    let mut buttons = Vec::new();
    for (tag, which) in [("$neu", -3), ("$neg", -2), ("$pos", -1)] {
        if f(vm, tag) != 0 {
            let label = vm.str_of(f(vm, tag))?;
            buttons.push((which, label, f(vm, &format!("{tag}l"))));
        }
    }
    let mut items = Vec::new();
    if f(vm, "$items") != 0 {
        let arr = vm.heap.array(f(vm, "$items")).cloned().unwrap_or_default();
        for it in arr {
            items.push(vm.str_of(it as u32)?);
        }
    }
    let dialog = Dialog { obj: d, title, message, buttons, items, items_listener: f(vm, "$itemsl"), view: f(vm, "$view") };
    vm.fw.dialogs.retain(|x| x.obj != d);
    vm.fw.dialogs.push(dialog);
    vm.fw.ui_dirty = true;
    Ok(())
}

fn uri_text(vm: &Vm, u: u32) -> String {
    let part = |k: &str| vm.heap.str(vm.heap.field(u, k) as u32).map(|s| s.to_string()).unwrap_or_default();
    let scheme = part("$scheme");
    let auth = part("$auth");
    let path = part("$path");
    let query = part("$query");
    let frag = part("$frag");
    let mut out = String::new();
    if !scheme.is_empty() {
        out.push_str(&scheme);
        out.push_str("://");
    }
    out.push_str(&auth);
    if !path.is_empty() {
        if !path.starts_with('/') {
            out.push('/');
        }
        out.push_str(&path);
    }
    if !query.is_empty() {
        out.push('?');
        out.push_str(&query);
    }
    if !frag.is_empty() {
        out.push('#');
        out.push_str(&frag);
    }
    out
}

fn fill_metrics(vm: &mut Vm, dm: u32) {
    if dm == 0 {
        return;
    }
    for (k, v) in [
        ("density", 1.0f32.to_bits() as u64),
        ("scaledDensity", 1.0f32.to_bits() as u64),
        ("xdpi", 160.0f32.to_bits() as u64),
        ("ydpi", 160.0f32.to_bits() as u64),
        ("widthPixels", 360),
        ("heightPixels", 740),
        ("densityDpi", 160),
    ] {
        vm.heap.set_field(dm, Rc::from(k), v);
    }
}

fn service_object(vm: &mut Vm, name: &str) -> u64 {
    let n = name.to_ascii_lowercase();
    if n.contains("layoutinflater") || n.contains("layout_inflater") {
        return inflater(vm);
    }
    let class = if n.contains("window") {
        "Landroid/view/WindowManager;"
    } else if n.contains("activitymanager") || n == "activity" {
        "Landroid/app/ActivityManager;"
    } else if n.contains("display") {
        "Landroid/hardware/display/DisplayManager;"
    } else if n.contains("input_method") || n.contains("inputmethod") {
        "Landroid/view/inputmethod/InputMethodManager;"
    } else if n.contains("notification") {
        "Landroid/app/NotificationManager;"
    } else if n.contains("clipboard") {
        "Landroid/content/ClipboardManager;"
    } else if n.contains("connectivity") {
        "Landroid/net/ConnectivityManager;"
    } else if n.contains("location") {
        "Landroid/location/LocationManager;"
    } else if n.contains("wifi") {
        "Landroid/net/wifi/WifiManager;"
    } else if n.contains("sensor") {
        "Landroid/hardware/SensorManager;"
    } else if n.contains("power") {
        "Landroid/os/PowerManager;"
    } else if n.contains("alarm") {
        "Landroid/app/AlarmManager;"
    } else if n.contains("vibrator") {
        "Landroid/os/Vibrator;"
    } else if n.contains("audio") {
        "Landroid/media/AudioManager;"
    } else if n.contains("phone") || n.contains("telephony") {
        "Landroid/telephony/TelephonyManager;"
    } else if n.contains("download") {
        "Landroid/app/DownloadManager;"
    } else if n.contains("storage") {
        "Landroid/os/storage/StorageManager;"
    } else if n.contains("uimode") || n.contains("ui_mode") {
        "Landroid/app/UiModeManager;"
    } else if n.contains("accessibility") {
        "Landroid/view/accessibility/AccessibilityManager;"
    } else if n.contains("keyguard") {
        "Landroid/app/KeyguardManager;"
    } else if n.contains("jobscheduler") || n.contains("job_scheduler") {
        "Landroid/app/job/JobScheduler;"
    } else if n.contains("search") {
        "Landroid/app/SearchManager;"
    } else {
        "Ljava/lang/Object;"
    };
    vm.heap.new_obj(class) as u64
}

fn join_file(parent: &str, child: &str) -> String {
    if child.starts_with('/') || parent.is_empty() {
        return child.to_string();
    }
    if parent.ends_with('/') {
        format!("{parent}{child}")
    } else {
        format!("{parent}/{child}")
    }
}

pub fn call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let class = c.class.clone();
    let n = &*c.name;
    if c.is_static {
        return static_call(vm, c);
    }
    let this = c.this();
    let native_kind = vm.heap.get(this).map(|o| match &o.native {
        Native::View(_) => 1,
        Native::Intent(_) => 2,
        Native::Prefs(_) => 3,
        _ => 0,
    });
    match native_kind {
        Some(1) => {
            if let Some(v) = widgets::view_call(vm, c)? {
                return Ok(Some(v));
            }
        }
        Some(2) => return bundle_like_call(vm, c),
        Some(3) => {
            let file = match vm.heap.get(this).map(|o| &o.native) {
                Some(Native::Prefs(f)) => f.clone(),
                _ => String::new(),
            };
            return prefs_call(vm, c, file);
        }
        _ => {}
    }
    if n == "<init>" {
        match &*class {
            "Landroid/content/Intent;" | "Landroid/os/Bundle;" | "Landroid/os/PersistableBundle;" => {
                let mut data = IntentData::default();
                let types = c.param_types();
                match types.as_slice() {
                    ["Landroid/content/Context;", "Ljava/lang/Class;"] => {
                        if let Some(Native::Class(t)) = vm.heap.get(c.obj(1)).map(|o| &o.native) {
                            data.target = Some(t.clone());
                        }
                    }
                    ["Ljava/lang/String;"] => data.action = opt_str(vm, c.obj(0)),
                    ["Ljava/lang/String;", "Landroid/net/Uri;"] => {
                        data.action = opt_str(vm, c.obj(0));
                        data.data = if c.obj(1) != 0 { Some(vm.str_of(c.obj(1))?) } else { None };
                    }
                    ["Landroid/content/Intent;"] | ["Landroid/os/Bundle;"] => {
                        if let Some(Native::Intent(src)) = vm.heap.get(c.obj(0)).map(|o| &o.native) {
                            data = IntentData { target: src.target.clone(), action: src.action.clone(), data: src.data.clone(), extras: src.extras.clone() };
                        }
                    }
                    _ => {}
                }
                if let Some(o) = vm.heap.get_mut(this) {
                    o.native = Native::Intent(Box::new(data));
                }
                return Ok(Some(0));
            }
            _ => {}
        }
        if &*class == "Ljava/io/File;" {
            let types = c.param_types();
            let path = match types.as_slice() {
                ["Ljava/lang/String;"] => vm.str_of(c.obj(0)).unwrap_or_default(),
                ["Ljava/lang/String;", "Ljava/lang/String;"] => join_file(&vm.str_of(c.obj(0)).unwrap_or_default(), &vm.str_of(c.obj(1)).unwrap_or_default()),
                ["Ljava/io/File;", "Ljava/lang/String;"] => {
                    let parent = vm.str_of(vm.heap.field(c.obj(0), "$s") as u32).unwrap_or_default();
                    join_file(&parent, &vm.str_of(c.obj(1)).unwrap_or_default())
                }
                _ => vm.str_of(c.obj(0)).unwrap_or_else(|_| "/".into()),
            };
            let h = s(vm, &path);
            vm.heap.set_field(this, Rc::from("$s"), h);
            return Ok(Some(0));
        }
        if &*class == "Landroid/os/Handler;" {
            return handler_call(vm, c);
        }
        if vm.is_assignable(&class, "Landroid/view/View;") {
            views::ensure_view(vm, this);
            return Ok(Some(0));
        }
        if let Some(v) = widgets::init_call(vm, c)? {
            return Ok(Some(v));
        }
    }
    if vm.is_assignable(&class, "Landroid/content/Context;") {
        if let Some(v) = context_call(vm, c)? {
            return Ok(Some(v));
        }
    }
    match &*class {
        "Landroid/view/Window;" | "Lcom/android/internal/policy/PhoneWindow;" => {
            return Ok(Some(match n {
                "getDecorView" => {
                    let act = vm.heap.field(this, "$act") as u32;
                    let act = if act == 0 { vm.fw.top_activity() } else { act };
                    let root = vm.fw.activities.iter().find(|a| a.obj == act).map(|a| a.content).unwrap_or(0);
                    if root != 0 { root as u64 } else { views::new_view(vm, "Landroid/widget/FrameLayout;") as u64 }
                }
                "getContext" => vm.fw.top_activity() as u64,
                "setStatusBarColor" | "setNavigationBarColor" | "setNavigationBarDividerColor" | "addFlags" | "clearFlags" | "setFlags"
                | "setSoftInputMode" | "setLayout" | "setBackgroundDrawable" | "setBackgroundDrawableResource" | "requestFeature" | "setTitle" => 0,
                _ => return Ok(None),
            }));
        }
        "Landroid/view/WindowManager;" => {
            return Ok(Some(match n {
                "getDefaultDisplay" => vm.heap.new_obj("Landroid/view/Display;") as u64,
                "addView" | "updateViewLayout" | "removeView" | "removeViewImmediate" => 0,
                _ => return Ok(None),
            }));
        }
        "Landroid/view/Display;" => {
            return Ok(Some(match n {
                "getMetrics" | "getRealMetrics" => {
                    fill_metrics(vm, c.obj(0));
                    0
                }
                "getWidth" => 360,
                "getHeight" => 740,
                "getRotation" => 0,
                _ => return Ok(None),
            }));
        }
        "Landroid/content/res/Resources;" => return resources_call(vm, c),
        "Landroid/widget/Toast;" => {
            return Ok(Some(match n {
                "show" => {
                    let t = vm.heap.field(this, "$text") as u32;
                    let text = vm.str_of(t)?;
                    vm.fw.log('I', "Toast", &text);
                    vm.fw.toasts.push(text);
                    0
                }
                "setText" => {
                    let v = if c.param_char(0) == b'I' {
                        let t = res_string(vm, c.int(0) as u32).unwrap_or_default();
                        s(vm, &t)
                    } else {
                        c.obj(0) as u64
                    };
                    vm.heap.set_field(this, Rc::from("$text"), v);
                    0
                }
                _ => 0,
            }));
        }
        "Landroid/view/LayoutInflater;" if n == "inflate" => {
            let types = c.param_types();
            let id = c.int(0) as u32;
            let root = if types.len() > 1 { c.obj(1) } else { 0 };
            let attach = if types.len() > 2 { c.int(2) != 0 } else { root != 0 };
            let ctx = vm.fw.top_activity();
            let v = views::inflate(vm, id, root, attach, ctx)?;
            return Ok(Some(if attach && root != 0 { root as u64 } else { v as u64 }));
        }
        "Landroid/app/ActionBar;" | "Landroidx/appcompat/app/ActionBar;" => {
            if n == "setTitle" {
                let t = if c.param_char(0) == b'I' { res_string(vm, c.int(0) as u32).unwrap_or_default() } else { vm.str_of(c.obj(0))? };
                let act = vm.heap.field(this, "$act") as u32;
                if let Some(i) = vm.fw.rec_for(act) {
                    vm.fw.activities[i].title = t;
                }
                vm.fw.ui_dirty = true;
            }
            return Ok(Some(0));
        }
        "Landroid/net/Uri$Builder;" => {
            let tag = match n {
                "scheme" => "$scheme",
                "authority" | "encodedAuthority" | "opaquePart" => "$auth",
                "path" | "encodedPath" | "appendPath" | "appendEncodedPath" => "$path",
                "query" | "encodedQuery" | "appendQueryParameter" => "$query",
                "fragment" | "encodedFragment" => "$frag",
                _ => "",
            };
            if !tag.is_empty() {
                if n == "appendPath" || n == "appendEncodedPath" {
                    let prev = vm.str_of(vm.heap.field(this, "$path") as u32).unwrap_or_default();
                    let extra = vm.str_of(c.obj(0)).unwrap_or_default();
                    let joined = if prev.is_empty() { format!("/{extra}") } else { format!("{prev}/{extra}") };
                    let h = s(vm, &joined);
                    vm.heap.set_field(this, Rc::from("$path"), h);
                } else if c.param_count() > 0 && c.param_char(0) == b'L' {
                    vm.heap.set_field(this, Rc::from(tag), c.obj(0) as u64);
                }
                return Ok(Some(this as u64));
            }
            if n == "build" || n == "toString" {
                let u = if n == "build" { vm.heap.new_obj("Landroid/net/Uri;") } else { this };
                for k in ["$scheme", "$auth", "$path", "$query", "$frag"] {
                    vm.heap.set_field(u, Rc::from(k), vm.heap.field(this, k));
                }
                let text = uri_text(vm, u);
                let h = s(vm, &text);
                vm.heap.set_field(u, Rc::from("$s"), h);
                return Ok(Some(if n == "build" { u as u64 } else { h }));
            }
            return Ok(None);
        }
        "Landroid/net/Uri;" => {
            let part = match n {
                "getScheme" => "$scheme",
                "getAuthority" | "getHost" | "getEncodedAuthority" => "$auth",
                "getPath" | "getEncodedPath" => "$path",
                "getQuery" | "getEncodedQuery" => "$query",
                "getFragment" | "getEncodedFragment" => "$frag",
                "toString" => "$s",
                _ => "",
            };
            if part == "$s" || n == "toString" {
                let cur = vm.heap.field(this, "$s") as u32;
                if cur != 0 {
                    return Ok(Some(cur as u64));
                }
                let text = uri_text(vm, this);
                return Ok(Some(s(vm, &text)));
            }
            if !part.is_empty() {
                let cur = vm.heap.field(this, part) as u32;
                if cur != 0 {
                    return Ok(Some(cur as u64));
                }
                return Ok(Some(s(vm, "")));
            }
            if n == "buildUpon" {
                let b = vm.heap.new_obj("Landroid/net/Uri$Builder;");
                for k in ["$scheme", "$auth", "$path", "$query", "$frag"] {
                    vm.heap.set_field(b, Rc::from(k), vm.heap.field(this, k));
                }
                return Ok(Some(b as u64));
            }
            return Ok(None);
        }
        "Ljava/util/UUID;" if n == "toString" => return Ok(Some(vm.heap.field(this, "$s"))),
        "Ljava/io/File;" => {
            let path = vm.str_of(vm.heap.field(this, "$s") as u32).unwrap_or_default();
            return Ok(Some(match n {
                "toString" | "getAbsolutePath" | "getPath" | "getCanonicalPath" => s(vm, &path),
                "getName" => {
                    let name = path.rsplit('/').next().unwrap_or(&path);
                    s(vm, name)
                }
                "getParent" | "getParentFile" => {
                    let parent = path.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
                    if n == "getParent" {
                        s(vm, parent)
                    } else {
                        let f = vm.heap.new_obj("Ljava/io/File;");
                        let h = s(vm, parent);
                        vm.heap.set_field(f, Rc::from("$s"), h);
                        f as u64
                    }
                }
                "exists" | "isDirectory" | "isFile" | "canRead" | "canWrite" | "mkdir" | "mkdirs" | "isAbsolute" => 1,
                "length" => 0,
                "delete" | "createNewFile" => 1,
                _ => return Ok(None),
            }));
        }
        "Landroid/app/AlertDialog;" | "Landroidx/appcompat/app/AlertDialog;" | "Landroid/app/Dialog;" => {
            return Ok(Some(match n {
                "show" => {
                    show_dialog(vm, this)?;
                    0
                }
                "dismiss" | "cancel" | "hide" => {
                    vm.fw.dialogs.retain(|d| d.obj != this);
                    vm.fw.ui_dirty = true;
                    0
                }
                "isShowing" => vm.fw.dialogs.iter().any(|d| d.obj == this) as u64,
                "setTitle" | "setMessage" => {
                    let tag = if n == "setTitle" { "$title" } else { "$msg" };
                    let v = if c.param_char(0) == b'I' {
                        let t = res_string(vm, c.int(0) as u32).unwrap_or_default();
                        s(vm, &t)
                    } else {
                        c.obj(0) as u64
                    };
                    vm.heap.set_field(this, Rc::from(tag), v);
                    0
                }
                _ => 0,
            }));
        }
        cl if cl.contains("AlertDialog$Builder") || cl.ends_with("MaterialAlertDialogBuilder;") => return dialog_builder_call(vm, c),
        "Landroid/os/Handler;" => return handler_call(vm, c),
        "Landroid/os/Message;" => {
            return Ok(Some(match n {
                "sendToTarget" => {
                    let h = vm.heap.field(this, "$target") as u32;
                    vm.fw.post_full(h, 0.0, h, "$msg", this, 0.0);
                    0
                }
                "recycle" => 0,
                _ => return Ok(None),
            }));
        }
        _ => {}
    }
    if vm.is_assignable(&class, "Landroid/os/CountDownTimer;") || &*class == "Landroid/os/CountDownTimer;" {
        match n {
            "start" => {
                let total = vm.heap.field(this, "$total") as i64 as f64;
                let end = vm.fw.now_ms + total;
                vm.heap.set_field(this, Rc::from("$end"), end.to_bits());
                vm.fw.timers.retain(|t| t.owner != this);
                vm.fw.post_full(this, 0.0, this, "$cdt", 0, 0.0);
                return Ok(Some(this as u64));
            }
            "cancel" => {
                vm.fw.timers.retain(|t| t.owner != this);
                return Ok(Some(0));
            }
            "onTick" | "onFinish" => return Ok(Some(0)),
            _ => {}
        }
    }
    if &*class == "Ljava/util/Timer;" {
        match n {
            "schedule" | "scheduleAtFixedRate" => {
                let task = c.obj(0);
                let delay = if c.param_char(1) == b'J' { c.long(1) as f64 } else { 0.0 };
                let period = if c.param_count() > 2 { c.long(2) as f64 } else { 0.0 };
                vm.fw.post_full(task, delay, this, "run()V", 0, period);
                return Ok(Some(0));
            }
            "cancel" | "purge" => {
                vm.fw.timers.retain(|t| t.owner != this);
                return Ok(Some(0));
            }
            _ => {}
        }
    }
    if vm.is_assignable(&class, "Ljava/util/TimerTask;") || &*class == "Ljava/util/TimerTask;" {
        if n == "cancel" {
            vm.fw.timers.retain(|t| t.target != this);
            return Ok(Some(1));
        }
    }
    if let Some(v) = stream_call(vm, c)? {
        return Ok(Some(v));
    }
    if let Some(v) = xml_call(vm, c)? {
        return Ok(Some(v));
    }
    widgets::other_call(vm, c)
}

fn flatten_xml(el: &super::binxml::XmlElement, out: &mut Vec<XmlEv>) {
    if !el.name.is_empty() {
        let attrs = el.attrs.iter().map(|a| (a.name.clone(), a.raw.clone().unwrap_or_default())).collect();
        out.push(XmlEv { kind: 2, name: el.name.clone(), attrs });
    }
    for child in &el.children {
        flatten_xml(child, out);
    }
    if !el.name.is_empty() {
        out.push(XmlEv { kind: 3, name: el.name.clone(), attrs: Vec::new() });
    }
}

fn xml_parser(vm: &mut Vm, id: u32) -> u32 {
    let mut events = Vec::new();
    if let Some(path) = vm.fw.res.file_path(id, false) {
        if let Some(bytes) = vm.fw.read_file(&path) {
            if let Ok(root) = super::binxml::parse_axml(&bytes) {
                flatten_xml(&root, &mut events);
            }
        }
    }
    let p = vm.heap.new_obj("Landroid/content/res/XmlResourceParser;");
    vm.fw.xml_parsers.push((p, XmlPull { events, pos: -1 }));
    p
}

fn xml_event(pull: &XmlPull) -> u64 {
    if pull.pos < 0 {
        0
    } else if (pull.pos as usize) >= pull.events.len() {
        1
    } else {
        pull.events[pull.pos as usize].kind as u64
    }
}

fn xml_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let class = &*c.class;
    if !class.ends_with("XmlResourceParser;") && !class.ends_with("XmlPullParser;") {
        return Ok(None);
    }
    let this = c.this();
    let n = &*c.name;
    if !vm.fw.xml_parsers.iter().any(|(id, _)| *id == this) {
        return Ok(Some(match n {
            "next" | "nextTag" | "nextToken" | "getEventType" => 1,
            "getAttributeCount" => 0,
            _ => 0,
        }));
    }
    if n == "next" || n == "nextToken" || n == "nextTag" {
        if let Some((_, pull)) = vm.fw.xml_parsers.iter_mut().find(|(id, _)| *id == this) {
            if pull.pos < 0 || (pull.pos as usize) < pull.events.len() {
                pull.pos += 1;
            }
            return Ok(Some(xml_event(pull)));
        }
    }
    let (_kind, name, attrs) = vm
        .fw
        .xml_parsers
        .iter()
        .find(|(id, _)| *id == this)
        .and_then(|(_, pull)| {
            if pull.pos < 0 {
                return None;
            }
            pull.events.get(pull.pos as usize).map(|e| (e.kind, e.name.clone(), e.attrs.clone()))
        })
        .unwrap_or((1, String::new(), Vec::new()));
    Ok(Some(match n {
        "getEventType" => vm.fw.xml_parsers.iter().find(|(id, _)| *id == this).map(|(_, p)| xml_event(p)).unwrap_or(1),
        "getName" => s(vm, &name),
        "getAttributeCount" => attrs.len() as u64,
        "getAttributeName" => s(vm, attrs.get(c.int(0) as usize).map(|(n, _)| n.as_str()).unwrap_or("")),
        "getAttributeValue" => {
            let val = if c.param_char(0) == b'I' {
                attrs.get(c.int(0) as usize).map(|(_, v)| v.clone())
            } else {
                let want = vm.str_of(c.obj(if c.param_count() > 1 { 1 } else { 0 }))?;
                attrs.iter().find(|(n, _)| n == &want).map(|(_, v)| v.clone())
            };
            match val {
                Some(v) => s(vm, &v),
                None => 0,
            }
        }
        "getText" => 0,
        _ => return Ok(None),
    }))
}

fn stream_src(vm: &Vm, this: u32) -> u32 {
    let src = vm.heap.field(this, "$src") as u32;
    if src != 0 { src } else { this }
}

fn stream_remaining(vm: &Vm, this: u32) -> i32 {
    let src = stream_src(vm, this);
    match vm.heap.get(src).map(|o| &o.native) {
        Some(Native::Stream { data, pos }) => data.len().saturating_sub(*pos) as i32,
        _ => 0,
    }
}

fn read_byte(vm: &mut Vm, this: u32) -> i32 {
    let src = stream_src(vm, this);
    let Some(o) = vm.heap.get_mut(src) else { return -1 };
    let Native::Stream { data, pos } = &mut o.native else { return -1 };
    if *pos >= data.len() {
        return -1;
    }
    let b = data[*pos];
    *pos += 1;
    b as i32
}

fn read_line(vm: &mut Vm, this: u32) -> VmResult<u64> {
    let src = stream_src(vm, this);
    let text = {
        let Some(o) = vm.heap.get_mut(src) else { return Ok(0) };
        let Native::Stream { data, pos } = &mut o.native else { return Ok(0) };
        if *pos >= data.len() {
            return Ok(0);
        }
        let start = *pos;
        let mut end = start;
        while end < data.len() && data[end] != b'\n' {
            end += 1;
        }
        let mut line_end = end;
        if line_end > start && data[line_end - 1] == b'\r' {
            line_end -= 1;
        }
        *pos = if end < data.len() { end + 1 } else { end };
        String::from_utf8_lossy(&data[start..line_end]).into_owned()
    };
    Ok(s(vm, &text))
}

fn take_bytes(vm: &mut Vm, this: u32, n: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..n {
        let b = read_byte(vm, this);
        if b < 0 {
            break;
        }
        out.push(b as u8);
    }
    out
}

fn open_asset(vm: &mut Vm, path: &str) -> VmResult<u64> {
    let clean = path.trim_start_matches('/');
    let data = vm.fw.read_file(&format!("assets/{clean}")).or_else(|| vm.fw.read_file(clean));
    let Some(data) = data else {
        return Err(vm.throw_new("Ljava/io/FileNotFoundException;", path));
    };
    let class = vm.heap.intern_class("Ljava/io/ByteArrayInputStream;");
    Ok(vm.heap.alloc(class, Native::Stream { data: Rc::new(data), pos: 0 }) as u64)
}

fn stream_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let class = &*c.class;
    if class == "Landroid/content/res/AssetManager;" {
        return Ok(Some(match &*c.name {
            "open" | "openNonAsset" => {
                let path = vm.str_of(c.obj(0))?;
                open_asset(vm, &path)?
            }
            "list" => vm.heap.new_array("[Ljava/lang/String;", Vec::new()) as u64,
            _ => return Ok(None),
        }));
    }
    if !class.contains("InputStream") && !class.ends_with("Reader;") {
        return Ok(None);
    }
    let this = c.this();
    let n = &*c.name;
    if n == "<init>" {
        if class.ends_with("ByteArrayInputStream;") && c.param_char(0) == b'[' {
            let raw = vm.heap.array(c.obj(0)).cloned().unwrap_or_default();
            let data: Vec<u8> = raw.into_iter().map(|b| b as u8).collect();
            if let Some(o) = vm.heap.get_mut(this) {
                o.native = Native::Stream { data: Rc::new(data), pos: 0 };
            }
        } else if class.ends_with("StringReader;") {
            let text = vm.str_of(c.obj(0)).unwrap_or_default();
            if let Some(o) = vm.heap.get_mut(this) {
                o.native = Native::Stream { data: Rc::new(text.into_bytes()), pos: 0 };
            }
        } else if c.param_count() > 0 && c.param_char(0) == b'L' {
            let arg = c.obj(0);
            let inner = vm.heap.field(arg, "$src");
            let src = if inner != 0 { inner } else { arg as u64 };
            vm.heap.set_field(this, Rc::from("$src"), src);
        }
        return Ok(Some(0));
    }
    Ok(Some(match n {
        "read" => {
            if c.param_count() == 0 || c.param_char(0) != b'[' {
                read_byte(vm, this) as u32 as u64
            } else {
                let arr = c.obj(0);
                let off = if c.param_count() > 1 { c.int(1).max(0) as usize } else { 0 };
                let want = if c.param_count() > 2 {
                    c.int(2).max(0) as usize
                } else {
                    vm.heap.array(arr).map(|a| a.len().saturating_sub(off)).unwrap_or(0)
                };
                let got = take_bytes(vm, this, want);
                if got.is_empty() && stream_remaining(vm, this) == 0 {
                    -1i32 as u32 as u64
                } else {
                    if let Some(a) = vm.heap.array_mut(arr) {
                        for (i, b) in got.iter().enumerate() {
                            if off + i < a.len() {
                                a[off + i] = *b as u64;
                            }
                        }
                    }
                    got.len() as u64
                }
            }
        }
        "readLine" => read_line(vm, this)?,
        "close" | "mark" | "reset" => 0,
        "skip" => {
            let n = c.long(0).max(0) as usize;
            take_bytes(vm, this, n).len() as u64
        }
        "available" => stream_remaining(vm, this) as u32 as u64,
        "ready" => (stream_remaining(vm, this) > 0) as u64,
        _ => return Ok(None),
    }))
}

fn handler_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    let n = &*c.name;
    let new_msg = |vm: &mut Vm, what: i32| -> u32 {
        let m = vm.heap.new_obj("Landroid/os/Message;");
        vm.heap.set_field(m, Rc::from("what"), what as u32 as u64);
        vm.heap.set_field(m, Rc::from("$target"), this as u64);
        m
    };
    Ok(Some(match n {
        "<init>" => {
            let types = c.param_types();
            if let Some(i) = types.iter().position(|t| *t == "Landroid/os/Handler$Callback;") {
                vm.heap.set_field(this, Rc::from("$cb"), c.obj(i) as u64);
            }
            0
        }
        "post" | "postAtFrontOfQueue" => {
            vm.fw.post(c.obj(0), 0.0, this, "run()V");
            1
        }
        "postDelayed" => {
            vm.fw.post(c.obj(0), c.long(1) as f64, this, "run()V");
            1
        }
        "postAtTime" => {
            let at = c.long(c.param_count() - 1) as f64;
            let now = vm.fw.now_ms;
            vm.fw.post(c.obj(0), at - now, this, "run()V");
            1
        }
        "removeCallbacks" => {
            let r = c.obj(0);
            vm.fw.timers.retain(|t| !(t.owner == this && t.target == r));
            0
        }
        "removeCallbacksAndMessages" => {
            vm.fw.timers.retain(|t| t.owner != this);
            0
        }
        "removeMessages" => {
            let what = c.int(0) as u32 as u64;
            let msgs: Vec<u32> = vm.fw.timers.iter().filter(|t| t.owner == this && &*t.key == "$msg").map(|t| t.arg).collect();
            let kill: Vec<u32> = msgs.into_iter().filter(|m| vm.heap.field(*m, "what") == what).collect();
            vm.fw.timers.retain(|t| !(t.owner == this && kill.contains(&t.arg)));
            0
        }
        "hasMessages" => {
            let what = c.int(0) as u32 as u64;
            vm.fw.timers.iter().any(|t| t.owner == this && &*t.key == "$msg" && vm.heap.field(t.arg, "what") == what) as u64
        }
        "sendEmptyMessage" | "sendEmptyMessageDelayed" => {
            let m = new_msg(vm, c.int(0));
            let delay = if c.param_count() > 1 { c.long(1) as f64 } else { 0.0 };
            vm.fw.post_full(this, delay, this, "$msg", m, 0.0);
            1
        }
        "sendMessage" | "sendMessageDelayed" => {
            let m = c.obj(0);
            vm.heap.set_field(m, Rc::from("$target"), this as u64);
            let delay = if c.param_count() > 1 { c.long(1) as f64 } else { 0.0 };
            vm.fw.post_full(this, delay, this, "$msg", m, 0.0);
            1
        }
        "obtainMessage" => {
            let what = if c.param_count() > 0 { c.int(0) } else { 0 };
            let m = new_msg(vm, what);
            match c.param_count() {
                2 => vm.heap.set_field(m, Rc::from("obj"), c.obj(1) as u64),
                3 | 4 => {
                    vm.heap.set_field(m, Rc::from("arg1"), c.int(1) as u32 as u64);
                    vm.heap.set_field(m, Rc::from("arg2"), c.int(2) as u32 as u64);
                    if c.param_count() == 4 {
                        vm.heap.set_field(m, Rc::from("obj"), c.obj(3) as u64);
                    }
                }
                _ => {}
            }
            m as u64
        }
        "handleMessage" | "dispatchMessage" => {
            if n == "dispatchMessage" {
                vm.call_virtual(this, "handleMessage(Landroid/os/Message;)V", &[c.obj(0)])?;
            }
            0
        }
        "getLooper" => vm.heap.new_obj("Landroid/os/Looper;") as u64,
        _ => return Ok(None),
    }))
}

/// Runs one due timer (Runnable, Handler message or CountDownTimer tick).
pub fn fire_timer(vm: &mut Vm, t: Timer) -> VmResult<()> {
    if t.period > 0.0 {
        let mut next = t.clone();
        next.due = vm.fw.now_ms + t.period;
        vm.fw.timer_seq += 1;
        next.seq = vm.fw.timer_seq;
        vm.fw.timers.push(next);
    }
    match &*t.key {
        "$msg" => {
            let cb = vm.heap.field(t.target, "$cb") as u32;
            if cb != 0 && vm.call_virtual(cb, "handleMessage(Landroid/os/Message;)Z", &[t.arg])? != 0 {
                return Ok(());
            }
            vm.call_virtual(t.target, "dispatchMessage(Landroid/os/Message;)V", &[t.arg])?;
        }
        "$cdt" => {
            let end = f64::from_bits(vm.heap.field(t.target, "$end"));
            let interval = (vm.heap.field(t.target, "$interval") as i64 as f64).max(1.0);
            let remaining = end - vm.fw.now_ms;
            if remaining <= 0.0 {
                vm.call_virtual(t.target, "onFinish()V", &[])?;
            } else {
                let r = remaining.round() as i64 as u64;
                vm.call_virtual(t.target, "onTick(J)V", &[r as u32, (r >> 32) as u32])?;
                let delay = interval.min(remaining);
                vm.fw.post_full(t.target, delay, t.target, "$cdt", 0, 0.0);
            }
        }
        key => {
            vm.call_virtual(t.target, key, &[])?;
        }
    }
    vm.fw.ui_dirty = true;
    Ok(())
}

fn parse_color(t: &str) -> Option<u32> {
    let named = match t.to_ascii_lowercase().as_str() {
        "red" => Some(0xffff0000),
        "blue" => Some(0xff0000ff),
        "green" => Some(0xff00ff00),
        "black" => Some(0xff000000),
        "white" => Some(0xffffffff),
        "gray" | "grey" => Some(0xff888888),
        "cyan" => Some(0xff00ffff),
        "magenta" => Some(0xffff00ff),
        "yellow" => Some(0xffffff00),
        "transparent" => Some(0),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    let h = t.strip_prefix('#')?;
    let v = u32::from_str_radix(h, 16).ok()?;
    match h.len() {
        6 => Some(0xff00_0000 | v),
        8 => Some(v),
        3 => {
            let (r, g, b) = ((v >> 8) & 0xf, (v >> 4) & 0xf, v & 0xf);
            Some(0xff00_0000 | (r * 17) << 16 | (g * 17) << 8 | b * 17)
        }
        _ => None,
    }
}

fn static_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let n = &*c.name;
    let class = &*c.class;
    Ok(Some(match class {
        "Landroid/util/Log;" => {
            let level = match n {
                "v" => 'V',
                "d" => 'D',
                "i" => 'I',
                "w" => 'W',
                "e" => 'E',
                "wtf" => 'F',
                "println" => 'I',
                "isLoggable" => return Ok(Some(1)),
                "getStackTraceString" => {
                    let t = vm.str_of(c.obj(0))?;
                    return Ok(Some(s(vm, &t)));
                }
                _ => return Ok(None),
            };
            let base = if n == "println" { 1 } else { 0 };
            let tag = vm.str_of(c.obj(base))?;
            let mut msg = if c.param_types().get(base + 1) == Some(&"Ljava/lang/Throwable;") {
                vm.str_of(c.obj(base + 1))?
            } else if c.param_count() > base + 1 {
                vm.str_of(c.obj(base + 1))?
            } else {
                String::new()
            };
            if c.param_count() > base + 2 && c.param_types().get(base + 2) == Some(&"Ljava/lang/Throwable;") {
                msg.push('\n');
                msg.push_str(&vm.str_of(c.obj(base + 2))?);
            }
            vm.fw.log(level, &tag, &msg);
            msg.len() as u64
        }
        "Landroid/widget/Toast;" if n == "makeText" => {
            let t = vm.heap.new_obj("Landroid/widget/Toast;");
            let text = if c.param_char(1) == b'I' {
                let x = res_string(vm, c.int(1) as u32).unwrap_or_default();
                s(vm, &x)
            } else {
                c.obj(1) as u64
            };
            vm.heap.set_field(t, Rc::from("$text"), text);
            t as u64
        }
        "Landroid/text/TextUtils;" => match n {
            "isEmpty" => (c.obj(0) == 0 || vm.str_of(c.obj(0))?.is_empty()) as u64,
            "equals" => jutil::fast_equals(vm, c.obj(0), c.obj(1))? as u64,
            "join" => {
                let sep = vm.str_of(c.obj(0))?;
                let items = jutil::collect_items(vm, c.obj(1))?;
                let mut parts = Vec::new();
                for x in items {
                    parts.push(vm.str_of(x)?);
                }
                s(vm, &parts.join(&sep))
            }
            "isDigitsOnly" => {
                let t = vm.str_of(c.obj(0))?;
                t.chars().all(|ch| ch.is_ascii_digit()) as u64
            }
            _ => return Ok(None),
        },
        "Landroid/graphics/Color;" => match n {
            "parseColor" => {
                let t = vm.str_of(c.obj(0))?;
                match parse_color(&t) {
                    Some(v) => v as u64,
                    None => return Err(vm.throw_new("Ljava/lang/IllegalArgumentException;", "Unknown color")),
                }
            }
            "rgb" => (0xff00_0000u32 | ((c.int(0) as u32 & 0xff) << 16) | ((c.int(1) as u32 & 0xff) << 8) | (c.int(2) as u32 & 0xff)) as u64,
            "argb" => (((c.int(0) as u32 & 0xff) << 24) | ((c.int(1) as u32 & 0xff) << 16) | ((c.int(2) as u32 & 0xff) << 8) | (c.int(3) as u32 & 0xff)) as u64,
            "red" => ((c.int(0) as u32 >> 16) & 0xff) as u64,
            "green" => ((c.int(0) as u32 >> 8) & 0xff) as u64,
            "blue" => (c.int(0) as u32 & 0xff) as u64,
            "alpha" => (c.int(0) as u32 >> 24) as u64,
            _ => return Ok(None),
        },
        "Landroid/os/SystemClock;" => match n {
            "uptimeMillis" | "elapsedRealtime" | "currentThreadTimeMillis" => vm.fw.now_ms as i64 as u64,
            "elapsedRealtimeNanos" => (vm.fw.now_ms * 1e6) as i64 as u64,
            "sleep" => 0,
            _ => return Ok(None),
        },
        "Landroid/view/LayoutInflater;" if n == "from" => inflater(vm),
        "Landroid/view/View;" if n == "inflate" => {
            let id = c.int(1) as u32;
            let root = c.obj(2);
            let ctx = c.obj(0);
            let v = views::inflate(vm, id, root, root != 0, ctx)?;
            if root != 0 { root as u64 } else { v as u64 }
        }
        "Landroid/view/View;" if n == "generateViewId" => {
            vm.fw.timer_seq += 1;
            (0x0100_0000 + vm.fw.timer_seq) as u32 as u64
        }
        "Landroidx/core/content/ContextCompat;" => match n {
            "getColor" => res_color(vm, c.int(1) as u32) as u64,
            "getString" => get_string(vm, c.int(1) as u32, 0)?,
            "startActivity" => {
                vm.fw.pending.push(Pending::Start { intent: c.obj(1), request: -1, from: c.obj(0) });
                0
            }
            "checkSelfPermission" => 0,
            "getDrawable" | "getColorStateList" => {
                let d = vm.heap.new_obj("Landroid/graphics/drawable/Drawable;");
                vm.heap.set_field(d, Rc::from("$res"), c.int(1) as u32 as u64);
                d as u64
            }
            _ => return Ok(None),
        },
        "Landroid/os/Looper;" => match n {
            "getMainLooper" | "myLooper" => vm.heap.new_obj("Landroid/os/Looper;") as u64,
            "prepare" | "loop" => 0,
            _ => return Ok(None),
        },
        "Landroid/os/Message;" if n == "obtain" => {
            let m = vm.heap.new_obj("Landroid/os/Message;");
            let types = c.param_types();
            if types.first() == Some(&"Landroid/os/Handler;") {
                vm.heap.set_field(m, Rc::from("$target"), c.obj(0) as u64);
                if types.len() > 1 {
                    vm.heap.set_field(m, Rc::from("what"), c.int(1) as u32 as u64);
                }
                if types.len() == 3 {
                    vm.heap.set_field(m, Rc::from("obj"), c.obj(2) as u64);
                }
                if types.len() >= 4 {
                    vm.heap.set_field(m, Rc::from("arg1"), c.int(2) as u32 as u64);
                    vm.heap.set_field(m, Rc::from("arg2"), c.int(3) as u32 as u64);
                }
                if types.len() == 5 {
                    vm.heap.set_field(m, Rc::from("obj"), c.obj(4) as u64);
                }
            }
            m as u64
        }
        "Landroid/net/Uri;" if n == "parse" => {
            let t = vm.str_of(c.obj(0))?;
            new_uri(vm, &t) as u64
        }
        "Landroid/preference/PreferenceManager;" | "Landroidx/preference/PreferenceManager;" if n == "getDefaultSharedPreferences" => {
            let name = format!("{}_preferences", vm.fw.package);
            prefs_obj(vm, &name)
        }
        "Landroid/text/Html;" if n == "fromHtml" => {
            let t = vm.str_of(c.obj(0))?;
            let mut out = String::new();
            let mut in_tag = false;
            for ch in t.chars() {
                match ch {
                    '<' => in_tag = true,
                    '>' => in_tag = false,
                    _ if !in_tag => out.push(ch),
                    _ => {}
                }
            }
            let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ").replace("&quot;", "\"");
            s(vm, &out)
        }
        "Landroid/util/TypedValue;" if n == "applyDimension" => {
            let unit = c.int(0);
            let v = c.float(1);
            let r = match unit {
                3 => v * 160.0 / 72.0,
                4 => v * 160.0,
                5 => v * 160.0 / 25.4,
                _ => v,
            };
            r.to_bits() as u64
        }
        "Landroid/os/Build$VERSION;" | "Landroid/os/Build;" => return Ok(None),
        "Landroid/net/Uri;" if n == "parse" || n == "withAppendedPath" => {
            if n == "parse" {
                let text = vm.str_of(c.obj(0))?;
                let u = vm.heap.new_obj("Landroid/net/Uri;");
                let h = s(vm, &text);
                vm.heap.set_field(u, Rc::from("$s"), h);
                if let Some((scheme, rest)) = text.split_once("://") {
                    let hs = s(vm, scheme);
                    vm.heap.set_field(u, Rc::from("$scheme"), hs);
                    let (auth, path) = rest.split_once('/').map(|(a, p)| (a, format!("/{p}"))).unwrap_or((rest, String::new()));
                    let (auth, query) = auth.split_once('?').unwrap_or((auth, ""));
                    let ha = s(vm, auth);
                    vm.heap.set_field(u, Rc::from("$auth"), ha);
                    if !path.is_empty() {
                        let hp = s(vm, &path);
                        vm.heap.set_field(u, Rc::from("$path"), hp);
                    }
                    if !query.is_empty() {
                        let hq = s(vm, query);
                        vm.heap.set_field(u, Rc::from("$query"), hq);
                    }
                }
                return Ok(Some(u as u64));
            }
            let base = c.obj(0);
            let extra = vm.str_of(c.obj(1))?;
            let u = vm.heap.new_obj("Landroid/net/Uri;");
            for k in ["$scheme", "$auth", "$query", "$frag"] {
                vm.heap.set_field(u, Rc::from(k), vm.heap.field(base, k));
            }
            let prev = vm.str_of(vm.heap.field(base, "$path") as u32).unwrap_or_default();
            let joined = if prev.ends_with('/') { format!("{prev}{extra}") } else { format!("{prev}/{extra}") };
            let hp = s(vm, &joined);
            vm.heap.set_field(u, Rc::from("$path"), hp);
            let text = uri_text(vm, u);
            let hs = s(vm, &text);
            vm.heap.set_field(u, Rc::from("$s"), hs);
            return Ok(Some(u as u64));
        }
        "Landroid/view/LayoutInflater;" if n == "from" => return Ok(Some(inflater(vm))),
        _ => return widgets::static_call(vm, c),
    }))
}

pub fn get_static(vm: &mut Vm, class: &str, name: &str) -> VmResult<Option<u64>> {
    Ok(Some(match (class, name) {
        ("Landroid/os/Build$VERSION;", "SDK_INT") => 34,
        ("Landroid/os/Build$VERSION;", "RELEASE") => s(vm, "14"),
        ("Landroid/os/Build;", "MODEL") => s(vm, "nekodroid"),
        ("Landroid/os/Build;", "MANUFACTURER") | ("Landroid/os/Build;", "BRAND") => s(vm, "nekodroid"),
        ("Landroid/os/Build;", "DEVICE") | ("Landroid/os/Build;", "PRODUCT") => s(vm, "wasm"),
        ("Landroid/graphics/Typeface;", "DEFAULT_BOLD") => {
            let t = vm.heap.new_obj("Landroid/graphics/Typeface;");
            vm.heap.set_field(t, Rc::from("$style"), 1);
            t as u64
        }
        ("Ljava/util/Locale;", _) => vm.heap.new_obj("Ljava/util/Locale;") as u64,
        ("Landroid/app/Activity;", "RESULT_OK") => -1i32 as u32 as u64,
        ("Landroid/app/Activity;", "RESULT_CANCELED") => 0,
        ("Landroid/app/Activity;", "RESULT_FIRST_USER") => 1,
        ("Landroid/content/Context;", "LAYOUT_INFLATER_SERVICE") => s(vm, "layout_inflater"),
        ("Landroid/content/Context;", "WINDOW_SERVICE") => s(vm, "window"),
        ("Landroid/content/Context;", "ACTIVITY_SERVICE") => s(vm, "activity"),
        ("Landroid/content/Context;", "INPUT_METHOD_SERVICE") => s(vm, "input_method"),
        ("Landroid/content/Context;", "NOTIFICATION_SERVICE") => s(vm, "notification"),
        ("Landroid/content/Context;", "CONNECTIVITY_SERVICE") => s(vm, "connectivity"),
        ("Landroid/content/Context;", "CLIPBOARD_SERVICE") => s(vm, "clipboard"),
        ("Landroid/content/Context;", "LOCATION_SERVICE") => s(vm, "location"),
        ("Landroid/content/Context;", "WIFI_SERVICE") => s(vm, "wifi"),
        ("Landroid/content/Context;", "SENSOR_SERVICE") => s(vm, "sensor"),
        ("Landroid/content/Context;", "POWER_SERVICE") => s(vm, "power"),
        ("Landroid/content/Context;", "ALARM_SERVICE") => s(vm, "alarm"),
        ("Landroid/content/Context;", "SEARCH_SERVICE") => s(vm, "search"),
        ("Landroid/content/Context;", "VIBRATOR_SERVICE") => s(vm, "vibrator"),
        ("Landroid/content/Context;", "AUDIO_SERVICE") => s(vm, "audio"),
        ("Landroid/content/Context;", "TELEPHONY_SERVICE") => s(vm, "phone"),
        ("Landroid/content/Context;", "DOWNLOAD_SERVICE") => s(vm, "download"),
        ("Landroid/content/Context;", "STORAGE_SERVICE") => s(vm, "storage"),
        ("Landroid/content/Context;", "UI_MODE_SERVICE") => s(vm, "uimode"),
        ("Landroid/content/Context;", "ACCESSIBILITY_SERVICE") => s(vm, "accessibility"),
        ("Landroid/content/Context;", "KEYGUARD_SERVICE") => s(vm, "keyguard"),
        ("Landroid/content/Context;", "JOB_SCHEDULER_SERVICE") => s(vm, "jobscheduler"),
        ("Landroid/content/Context;", "DISPLAY_SERVICE") => s(vm, "display"),
        _ => return Ok(None),
    }))
}

pub fn float_str(v: f32) -> String {
    java_float(v)
}
