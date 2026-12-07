//! APK session: load dex + resources, launch the MAIN activity, pump the UI.

use std::io::{Cursor, Read};
use std::rc::Rc;

use zip::ZipArchive;

use super::arsc::ResTable;
use super::binxml::{self, TYPE_REFERENCE, TYPE_STRING, XmlElement};
use super::dexfile::Dex;
use super::framework::{self, ActivityRec, FwState, Pending};
use super::native;
use super::views::{self, view_json};
use super::vm::{Flow, Vm, VmResult, pretty_class};

pub struct Session {
    pub vm: Vm,
    pub package: String,
    pub label: String,
    pub launcher: String,
    app_class: String,
}

fn read_zip_entry(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<Vec<u8>> {
    let mut f = archive.by_name(name).ok()?;
    let mut buf = Vec::with_capacity(f.size() as usize);
    f.read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn dex_index(name: &str) -> u32 {
    if name == "classes.dex" {
        return 1;
    }
    name.trim_start_matches("classes").trim_end_matches(".dex").parse().unwrap_or(u32::MAX)
}

fn class_desc(package: &str, name: &str) -> String {
    let dotted = if let Some(rest) = name.strip_prefix('.') {
        format!("{package}.{rest}")
    } else if name.contains('.') {
        name.to_string()
    } else {
        format!("{package}.{name}")
    };
    format!("L{};", dotted.replace('.', "/"))
}

fn attr_text(res: &ResTable, el: &XmlElement, name: &str) -> Option<String> {
    let a = el.attr(name)?;
    match a.value.ty {
        TYPE_STRING => a.raw.clone(),
        TYPE_REFERENCE => res.string(a.value.data),
        _ => a.raw.clone(),
    }
}

struct ManifestInfo {
    package: String,
    label: String,
    launcher: String,
    app_class: String,
    labels: Vec<(String, String)>,
}

fn read_manifest(xml: &XmlElement, res: &ResTable) -> ManifestInfo {
    let package = attr_text(res, xml, "package").unwrap_or_default();
    let app = xml.children.iter().find(|c| c.name == "application");
    let label = app.and_then(|a| attr_text(res, a, "label")).unwrap_or_default();
    let app_class = app.and_then(|a| attr_text(res, a, "name")).map(|n| class_desc(&package, &n)).unwrap_or_default();
    let mut launcher = String::new();
    let mut labels = Vec::new();
    if let Some(app) = app {
        for act in &app.children {
            if act.name != "activity" && act.name != "activity-alias" {
                continue;
            }
            let Some(name) = attr_text(res, act, "name") else { continue };
            let desc = class_desc(&package, &name);
            if let Some(l) = attr_text(res, act, "label") {
                labels.push((desc.clone(), l));
            }
            let mut main = false;
            let mut launch = false;
            for filter in act.children.iter().filter(|c| c.name == "intent-filter") {
                for child in &filter.children {
                    let n = attr_text(res, child, "name").unwrap_or_default();
                    if child.name == "action" && n == "android.intent.action.MAIN" {
                        main = true;
                    }
                    if child.name == "category" && n == "android.intent.category.LAUNCHER" {
                        launch = true;
                    }
                }
            }
            if main && launch && launcher.is_empty() {
                launcher = desc;
            }
        }
    }
    ManifestInfo { package, label, launcher, app_class, labels }
}

impl Session {
    pub fn load(apk: &[u8]) -> Result<Session, String> {
        if apk.len() < 4 || &apk[0..2] != b"PK" {
            return Err("not an APK (missing PK header)".into());
        }
        let mut archive = ZipArchive::new(Cursor::new(apk)).map_err(|e| format!("bad zip: {e}"))?;
        let mut dex_names: Vec<String> = (0..archive.len())
            .filter_map(|i| archive.by_index(i).ok().map(|f| f.name().to_string()))
            .filter(|n| n == "classes.dex" || (n.starts_with("classes") && n.ends_with(".dex")))
            .collect();
        dex_names.sort_by_key(|n| (dex_index(n), n.clone()));
        if dex_names.is_empty() {
            return Err("APK has no classes.dex".into());
        }
        let mut dexes = Vec::new();
        for name in &dex_names {
            let bytes = read_zip_entry(&mut archive, name).ok_or_else(|| format!("cannot read {name}"))?;
            dexes.push(Dex::parse(&bytes).map_err(|e| format!("{name}: {e}"))?);
        }
        let arsc = read_zip_entry(&mut archive, "resources.arsc").unwrap_or_default();
        let res = if arsc.is_empty() { ResTable::default() } else { ResTable::parse(&arsc).unwrap_or_default() };
        let manifest_bytes = read_zip_entry(&mut archive, "AndroidManifest.xml").ok_or("APK has no manifest")?;
        let xml = binxml::parse_axml(&manifest_bytes)?;
        let info = read_manifest(&xml, &res);
        if info.launcher.is_empty() {
            return Err(format!("no launcher activity in {} ({} classes)", info.package, dexes.iter().map(|d| d.classes.len()).sum::<usize>()));
        }
        let mut fw = FwState { apk: Rc::new(apk.to_vec()), res, package: info.package.clone(), app_label: info.label.clone(), ..FwState::default() };
        for (desc, label) in info.labels {
            fw.activity_labels.insert(desc, label);
        }
        let mut vm = Vm::new(dexes, fw);
        vm.step_limit = 5_000_000;
        Ok(Session { vm, package: info.package, label: info.label, launcher: info.launcher, app_class: info.app_class })
    }

    pub fn info_json(&self) -> String {
        format!(
            r#"{{"package":{},"label":{},"activity":{},"classes":{}}}"#,
            views::json_string(&self.package),
            views::json_string(&self.label),
            views::json_string(&pretty_class(&self.launcher)),
            self.vm.classes.len(),
        )
    }

    pub fn launch(&mut self) -> Result<(), String> {
        if let Err(f) = self.start_application() {
            let msg = native::fatal_from(&mut self.vm, f);
            self.vm.fw.log('E', "nekodroid", &msg);
            self.vm.fw.launch_note = Some(msg.clone());
            return if self.content_root() != 0 { Ok(()) } else { Err(msg) };
        }
        let class = self.launcher.clone();
        let title = self.vm.fw.activity_labels.get(class.as_str()).cloned().filter(|s| !s.is_empty()).unwrap_or_else(|| self.label.clone());
        self.vm.fw.now_ms = 0.0;
        self.vm.fw.wall_ms = 1_700_000_000_000.0;
        match self.start_activity(&class, 0, -1, 0, &title) {
            Ok(()) => match self.drain() {
                Ok(()) => Ok(()),
                Err(msg) => {
                    self.vm.fw.log('E', "nekodroid", &msg);
                    self.vm.fw.launch_note = Some(msg);
                    Ok(())
                }
            },
            Err(f) => {
                let msg = native::fatal_from(&mut self.vm, f);
                self.vm.fw.log('E', "nekodroid", &msg);
                self.vm.fw.launch_note = Some(msg.clone());
                if self.content_root() != 0 {
                    let _ = self.drain();
                    Ok(())
                } else {
                    Err(msg)
                }
            }
        }
    }

    pub fn step(&mut self) -> Result<bool, String> {
        match self.pump() {
            Ok(more) => Ok(more),
            Err(f) => Err(native::fatal_from(&mut self.vm, f)),
        }
    }

    pub fn run_batch(&mut self, _n: u32) -> Result<u32, String> {
        let before = self.vm.steps;
        self.drain()?;
        Ok((self.vm.steps - before).min(u32::MAX as u64) as u32)
    }

    pub fn logs_text(&self) -> String {
        self.vm.fw.logs.join("\n")
    }

    pub fn canvas_text(&self) -> String {
        let root = self.content_root();
        if root == 0 {
            return String::new();
        }
        let mut lines = Vec::new();
        self.collect_text(root, &mut lines);
        lines.join("\n")
    }

    pub fn ui_json(&self) -> String {
        let mut out = String::from("{\"package\":");
        out.push_str(&views::json_string(&self.package));
        out.push_str(",\"label\":");
        out.push_str(&views::json_string(&self.label));
        let title = self.vm.fw.activities.iter().rev().find(|a| !a.finishing).map(|a| a.title.clone()).unwrap_or_default();
        let activity = self.vm.fw.activities.iter().rev().find(|a| !a.finishing).map(|a| pretty_class(&a.class)).unwrap_or_default();
        out.push_str(",\"title\":");
        out.push_str(&views::json_string(&title));
        out.push_str(",\"activity\":");
        out.push_str(&views::json_string(&activity));
        out.push_str(&format!(",\"stack\":{},\"root\":", self.vm.fw.activities.iter().filter(|a| !a.finishing).count()));
        let root = self.content_root();
        if root == 0 {
            out.push_str("null");
        } else {
            view_json(&self.vm, root, &mut out, 0);
        }
        out.push_str(",\"toasts\":[");
        for (i, t) in self.vm.fw.toasts.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&views::json_string(t));
        }
        out.push_str("],\"dialogs\":[");
        for (i, d) in self.vm.fw.dialogs.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!("{{\"obj\":{},\"title\":{},\"message\":{},\"buttons\":[", d.obj, views::json_string(&d.title), views::json_string(&d.message)));
            for (j, (which, label, _)) in d.buttons.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                out.push_str(&format!("{{\"which\":{which},\"label\":{}}}", views::json_string(label)));
            }
            out.push_str("],\"items\":[");
            for (j, item) in d.items.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                out.push_str(&views::json_string(item));
            }
            out.push_str("],\"view\":");
            if d.view == 0 {
                out.push_str("null");
            } else {
                view_json(&self.vm, d.view, &mut out, 0);
            }
            out.push('}');
        }
        out.push_str("],\"error\":");
        match &self.vm.fw.launch_note {
            Some(e) => out.push_str(&views::json_string(e)),
            None => out.push_str("null"),
        }
        out.push('}');
        out
    }

    pub fn click(&mut self, handle: u32) -> Result<(), String> {
        match self.dispatch_click(handle) {
            Ok(()) => self.drain(),
            Err(f) => Err(native::fatal_from(&mut self.vm, f)),
        }
    }

    pub fn set_text(&mut self, handle: u32, text: &str) -> Result<(), String> {
        match self.dispatch_text(handle, text) {
            Ok(()) => self.drain(),
            Err(f) => Err(native::fatal_from(&mut self.vm, f)),
        }
    }

    pub fn back(&mut self) -> Result<(), String> {
        if super::series::pop(&mut self.vm) {
            self.vm.fw.ui_dirty = true;
            return self.drain();
        }
        let top = self.vm.fw.top_activity();
        if top == 0 {
            return Ok(());
        }
        self.vm.fw.pending.push(Pending::Finish(top));
        self.drain()
    }

    /// `which` is the dialog button (-1/-2/-3). `item` >= 0 selects a list row instead.
    pub fn dialog(&mut self, obj: u32, which: i32, item: i32) -> Result<(), String> {
        match self.dispatch_dialog(obj, which, item) {
            Ok(()) => self.drain(),
            Err(f) => Err(native::fatal_from(&mut self.vm, f)),
        }
    }

    pub fn asset(&self, path: &str) -> Option<Vec<u8>> {
        self.vm.fw.read_file(path)
    }

    pub fn files(&self, prefix: &str) -> String {
        self.vm.fw.list_files(prefix)
    }

    fn content_root(&self) -> u32 {
        self.vm.fw.activities.iter().rev().find(|a| !a.finishing).map(|a| a.content).unwrap_or(0)
    }

    fn collect_text(&self, obj: u32, out: &mut Vec<String>) {
        let Some(n) = self.vm.heap.view(obj) else { return };
        if n.visibility == 8 {
            return;
        }
        if !n.text.is_empty() {
            out.push(n.text.clone());
        }
        for &c in &n.children {
            self.collect_text(c, out);
        }
    }

    fn drain(&mut self) -> Result<(), String> {
        for _ in 0..256 {
            match self.pump() {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(f) => return Err(native::fatal_from(&mut self.vm, f)),
            }
        }
        Err("event queue did not settle".into())
    }

    fn pump(&mut self) -> VmResult<bool> {
        if !self.vm.fw.pending.is_empty() {
            let ev = self.vm.fw.pending.remove(0);
            match ev {
                Pending::Start { intent, request, from } => self.open_intent(intent, request, from)?,
                Pending::Finish(obj) => self.finish_activity(obj)?,
            }
            return Ok(true);
        }
        if let Some(i) = self.vm.fw.timers.iter().position(|t| t.due <= self.vm.fw.now_ms) {
            let t = self.vm.fw.timers.remove(i);
            framework::fire_timer(&mut self.vm, t)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn open_intent(&mut self, intent: u32, request: i32, from: u32) -> VmResult<()> {
        let (target, data) = match self.vm.heap.get(intent).map(|o| &o.native) {
            Some(super::heap::Native::Intent(d)) => (d.target.clone(), d.data.clone()),
            _ => (None, None),
        };
        let Some(class) = target else {
            if let Some(url) = data.filter(|u| u.starts_with("http")) {
                self.vm.fw.log('I', "Intent", &format!("open {url}"));
                self.vm.fw.open_urls.push(url);
            } else {
                self.vm.fw.log('W', "Intent", "startActivity with no component");
            }
            return Ok(());
        };
        if !self.vm.is_app_class(&class) {
            return Err(Flow::Fatal(format!("activity {} is not in this APK", pretty_class(&class))));
        }
        let title = self.vm.fw.activity_labels.get(class.as_ref()).cloned().filter(|s| !s.is_empty()).unwrap_or_else(|| self.label.clone());
        self.start_activity(&class, intent, request, from, &title)
    }

    fn start_application(&mut self) -> VmResult<()> {
        let class = self.app_class.clone();
        if class.is_empty() || !self.vm.is_app_class(&class) {
            return Ok(());
        }
        let obj = self.vm.construct(&class, "<init>()V", &[])?;
        self.vm.fw.app_obj = obj;
        if self.vm.has_app_method(obj, "attachBaseContext(Landroid/content/Context;)V") {
            self.vm.call_virtual(obj, "attachBaseContext(Landroid/content/Context;)V", &[obj])?;
        }
        if self.vm.has_app_method(obj, "onCreate()V") {
            self.vm.call_virtual(obj, "onCreate()V", &[])?;
        }
        Ok(())
    }

    fn start_activity(&mut self, class: &str, intent: u32, request: i32, from: u32, title: &str) -> VmResult<()> {
        if let Some(cur) = self.vm.fw.top_activity().checked_sub(0).filter(|&c| c != 0) {
            let _ = self.vm.call_virtual(cur, "onPause()V", &[]);
            let _ = self.vm.call_virtual(cur, "onStop()V", &[]);
        }
        let obj = self.vm.construct(class, "<init>()V", &[])?;
        let class_rc: Rc<str> = self.vm.heap.intern_class(class);
        self.vm.fw.activities.push(ActivityRec {
            obj,
            class: class_rc,
            intent,
            content: 0,
            title: title.to_string(),
            finishing: false,
            request_code: request,
            caller: from,
            result_code: 0,
            result_data: 0,
        });
        self.vm.call_virtual(obj, "onCreate(Landroid/os/Bundle;)V", &[0])?;
        self.vm.call_virtual(obj, "onStart()V", &[])?;
        self.vm.call_virtual(obj, "onResume()V", &[])?;
        self.vm.fw.ui_dirty = true;
        Ok(())
    }

    fn finish_activity(&mut self, obj: u32) -> VmResult<()> {
        let Some(i) = self.vm.fw.activity_index(obj) else { return Ok(()) };
        if self.vm.fw.activities[i].finishing {
            return Ok(());
        }
        self.vm.fw.activities[i].finishing = true;
        let caller = self.vm.fw.activities[i].caller;
        let request = self.vm.fw.activities[i].request_code;
        let code = self.vm.fw.activities[i].result_code;
        let data = self.vm.fw.activities[i].result_data;
        let _ = self.vm.call_virtual(obj, "onPause()V", &[]);
        let _ = self.vm.call_virtual(obj, "onStop()V", &[]);
        let _ = self.vm.call_virtual(obj, "onDestroy()V", &[]);
        self.vm.fw.activities.retain(|a| a.obj != obj);
        if request >= 0 && caller != 0 && self.vm.fw.activity_index(caller).is_some() {
            let _ = self.vm.call_virtual(caller, "onActivityResult(IILandroid/content/Intent;)V", &[request as u32, code as u32, data]);
        }
        if let Some(prev) = self.vm.fw.top_activity().checked_sub(0).filter(|&c| c != 0) {
            let _ = self.vm.call_virtual(prev, "onRestart()V", &[]);
            let _ = self.vm.call_virtual(prev, "onStart()V", &[]);
            let _ = self.vm.call_virtual(prev, "onResume()V", &[]);
        }
        self.vm.fw.ui_dirty = true;
        Ok(())
    }

    fn dispatch_click(&mut self, handle: u32) -> VmResult<()> {
        self.vm.steps = 0;
        let Some(kind) = self.vm.heap.view(handle).map(|v| v.kind) else {
            return Ok(());
        };
        if kind.is_compound() {
            let (now, listener) = {
                let Some(v) = self.vm.heap.view_mut(handle) else { return Ok(()) };
                v.checked = !v.checked;
                (v.checked, v.on_checked)
            };
            if listener != 0 {
                self.vm.call_virtual(listener, "onCheckedChanged(Landroid/widget/CompoundButton;Z)V", &[handle, now as u32])?;
            }
        }
        let (listener, xml, act) = {
            let v = self.vm.heap.view(handle);
            (v.map(|n| n.on_click).unwrap_or(0), v.and_then(|n| n.xml_onclick.clone()), self.vm.fw.top_activity())
        };
        if let Some(name) = xml.as_deref().filter(|name| name.starts_with("atsu-")) {
            super::series::handle(&mut self.vm, name);
        } else if listener != 0 {
            let sign_in = self.vm.heap.class_of(listener).is_some_and(|c| c.contains("SignInScreen"));
            if self.vm.has_app_method(listener, "invoke()Ljava/lang/Object;") {
                if let Err(err) = self.vm.call_virtual(listener, "invoke()Ljava/lang/Object;", &[]) {
                    let msg = native::fatal_from(&mut self.vm, err);
                    self.vm.fw.log('W', "nekodroid", &msg);
                }
                if sign_in {
                    super::series::submit_sign_in(&mut self.vm);
                } else if self.vm.fw.compose_pane != 0 && self.vm.fw.atsu_stack.is_empty() {
                    if let Some(class) = self.vm.heap.class_of(self.vm.fw.compose_tab) {
                        let class = class.to_string();
                        let _ = super::compose::show_tab(&mut self.vm, &class);
                    }
                }
            } else {
                self.vm.call_virtual(listener, "onClick(Landroid/view/View;)V", &[handle])?;
            }
        } else if let Some(name) = xml {
            if let Some(class) = name.strip_prefix("compose-tab:") {
                self.vm.fw.atsu_stack.clear();
                super::compose::show_tab(&mut self.vm, class)?;
            } else if act != 0 {
                let key = format!("{name}(Landroid/view/View;)V");
                self.vm.call_virtual(act, &key, &[handle])?;
            }
        }
        self.vm.fw.ui_dirty = true;
        Ok(())
    }

    fn dispatch_text(&mut self, handle: u32, text: &str) -> VmResult<()> {
        let watchers = {
            let Some(v) = self.vm.heap.view_mut(handle) else { return Ok(()) };
            v.text = text.to_string();
            v.watchers.clone()
        };
        self.vm.fw.ui_dirty = true;
        if !watchers.is_empty() {
            let editable = self.vm.heap.new_str(text);
            for w in watchers {
                let _ = self.vm.call_virtual(w, "afterTextChanged(Landroid/text/Editable;)V", &[editable]);
            }
        }
        Ok(())
    }

    fn dispatch_dialog(&mut self, obj: u32, which: i32, item: i32) -> VmResult<()> {
        let Some(pos) = self.vm.fw.dialogs.iter().position(|d| d.obj == obj || obj == 0) else { return Ok(()) };
        let d = self.vm.fw.dialogs[pos].clone();
        self.vm.fw.dialogs.remove(pos);
        self.vm.fw.ui_dirty = true;
        if item >= 0 {
            if d.items_listener != 0 {
                self.vm.call_virtual(d.items_listener, "onClick(Landroid/content/DialogInterface;I)V", &[d.obj, item as u32])?;
            }
        } else if let Some((_, _, listener)) = d.buttons.iter().find(|(w, _, _)| *w == which) {
            if *listener != 0 {
                self.vm.call_virtual(*listener, "onClick(Landroid/content/DialogInterface;I)V", &[d.obj, which as u32])?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counter() -> Session {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/apks/counter.apk")).expect("counter.apk");
        let mut s = Session::load(&bytes).unwrap_or_else(|e| panic!("load: {e}"));
        s.launch().unwrap_or_else(|e| panic!("launch: {e}"));
        s
    }

    fn view_by_name(s: &Session, name: &str) -> u32 {
        let id = s.vm.fw.res.id_of("id", name).unwrap_or_else(|| panic!("no id {name}"));
        let root = s.content_root();
        let h = views::find_by_id(&s.vm, root, id as i32);
        assert_ne!(h, 0, "view {name} not in hierarchy");
        h
    }

    #[test]
    fn counter_apk_runs_its_ui() {
        let mut s = counter();
        assert_eq!(s.package, "com.neko.counter");
        assert_eq!(s.label, "Neko Counter");
        let label = view_by_name(&s, "count_label");
        assert_eq!(s.vm.heap.view(label).unwrap().text, "0");
        assert!(s.logs_text().contains("fib(20)=6765"), "{}", s.logs_text());

        s.click(view_by_name(&s, "inc_button")).unwrap();
        assert_eq!(s.vm.heap.view(view_by_name(&s, "count_label")).unwrap().text, "1");
        s.click(view_by_name(&s, "double_mode")).unwrap();
        s.click(view_by_name(&s, "inc_button")).unwrap();
        assert_eq!(s.vm.heap.view(view_by_name(&s, "count_label")).unwrap().text, "3");

        s.set_text(view_by_name(&s, "name_input"), "  Neko  ").unwrap();
        s.click(view_by_name(&s, "greet_button")).unwrap();
        assert_eq!(s.vm.heap.view(view_by_name(&s, "greeting")).unwrap().text, "Hello, Neko!");

        s.click(view_by_name(&s, "reset_button")).unwrap();
        assert_eq!(s.vm.heap.view(view_by_name(&s, "count_label")).unwrap().text, "0");
        assert!(s.vm.fw.toasts.iter().any(|t| t.contains("reset")), "{:?}", s.vm.fw.toasts);

        s.click(view_by_name(&s, "stats_button")).unwrap();
        assert_eq!(s.vm.fw.activities.len(), 2);
        let header = view_by_name(&s, "stats_header");
        assert_eq!(s.vm.heap.view(header).unwrap().text, "Count is 0");
        let ui = s.ui_json();
        assert!(ui.contains("fizz"), "{ui}");
        assert!(ui.contains("bronze") || s.logs_text().contains("bronze") || ui.contains("primes") || s.canvas_text().contains("2, 3, 5"), "{ui}");

        s.back().unwrap();
        assert_eq!(s.vm.fw.activities.len(), 1);
        assert!(s.ui_json().contains("Tap +1"), "{}", s.ui_json());
    }

    fn world() -> Session {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/apks/world.apk")).expect("world.apk");
        let mut s = Session::load(&bytes).unwrap_or_else(|e| panic!("load: {e}"));
        s.launch().unwrap_or_else(|e| panic!("launch: {e}"));
        s
    }

    #[test]
    fn androidx_apk_skips_bundled_framework_and_shows_fragment() {
        let mut s = world();
        assert_eq!(s.package, "com.neko.world");
        assert_eq!(s.label, "World Notes");
        assert!(s.vm.classes.keys().all(|k| !k.starts_with("Landroidx/")), "bundled AndroidX was interpreted");
        let logs = s.logs_text();
        assert!(!logs.contains("bytecode"), "{logs}");
        assert!(s.vm.fw.launch_note.is_none(), "{logs}");
        assert!(s.ui_json().contains("Hello from AndroidX"), "{}", s.ui_json());
        s.click(view_by_name(&s, "tap")).unwrap();
        assert!(s.ui_json().contains("tapped"), "{}", s.ui_json());
    }

    #[test]
    fn garbage_is_rejected() {
        let err = match Session::load(b"not an apk") {
            Err(e) => e,
            Ok(_) => panic!("garbage parsed as an apk"),
        };
        assert!(err.contains("not an APK"), "{err}");
    }
}
