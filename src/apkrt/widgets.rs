//! View method HLE and the small framework types that hang off views
//! (listeners, layout params, drawables, animations, live data).

use std::rc::Rc;

use super::framework::{self, res_string};
use super::heap::Native;
use super::native::s;
use super::views::{self, ViewKind};
use super::vm::{NativeCall, Vm, VmResult};

fn text_arg(vm: &mut Vm, c: &NativeCall, i: usize) -> VmResult<String> {
    if c.param_char(i) == b'I' {
        Ok(res_string(vm, c.int(i) as u32).unwrap_or_default())
    } else if c.param_char(i) == b'L' {
        vm.str_of(c.obj(i))
    } else {
        Ok(String::new())
    }
}

fn put_text(vm: &mut Vm, view: u32, text: String) -> VmResult<()> {
    let watchers = {
        let Some(n) = vm.heap.view_mut(view) else { return Ok(()) };
        n.text = text.clone();
        n.watchers.clone()
    };
    vm.fw.ui_dirty = true;
    if watchers.is_empty() {
        return Ok(());
    }
    let editable = s(vm, &text) as u32;
    for w in watchers {
        let _ = vm.call_virtual(w, "beforeTextChanged(Ljava/lang/CharSequence;III)V", &[editable, 0, 0, text.encode_utf16().count() as u32]);
        let _ = vm.call_virtual(w, "onTextChanged(Ljava/lang/CharSequence;III)V", &[editable, 0, 0, text.encode_utf16().count() as u32]);
        vm.call_virtual(w, "afterTextChanged(Landroid/text/Editable;)V", &[editable])?;
    }
    Ok(())
}

pub fn view_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let this = c.this();
    let n = &*c.name;
    let kind = vm.heap.view(this).map(|v| v.kind);
    let r = match n {
        "setOnClickListener" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.on_click = c.obj(0);
                v.clickable = true;
            }
            0
        }
        "setOnLongClickListener" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.on_long_click = c.obj(0);
            }
            0
        }
        "setOnCheckedChangeListener" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.on_checked = c.obj(0);
            }
            0
        }
        "setOnSeekBarChangeListener" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.on_seek = c.obj(0);
            }
            0
        }
        "setOnItemClickListener" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.on_item_click = c.obj(0);
            }
            0
        }
        "setOnItemSelectedListener" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.on_item_selected = c.obj(0);
            }
            0
        }
        "addTextChangedListener" => {
            if let Some(v) = vm.heap.view_mut(this) {
                let w = c.obj(0);
                if w != 0 && !v.watchers.contains(&w) {
                    v.watchers.push(w);
                }
            }
            0
        }
        "removeTextChangedListener" => {
            if let Some(v) = vm.heap.view_mut(this) {
                let w = c.obj(0);
                v.watchers.retain(|&x| x != w);
            }
            0
        }
        "setText" | "setHint" | "append" => {
            let incoming = text_arg(vm, c, 0)?;
            if n == "setHint" {
                if let Some(v) = vm.heap.view_mut(this) {
                    v.hint = incoming;
                }
                vm.fw.ui_dirty = true;
            } else if n == "append" {
                let cur = vm.heap.view(this).map(|v| v.text.clone()).unwrap_or_default();
                put_text(vm, this, cur + &incoming)?;
            } else {
                put_text(vm, this, incoming)?;
            }
            0
        }
        "getText" | "getHint" | "getEditableText" => {
            let t = vm.heap.view(this).map(|v| if n == "getHint" { v.hint.clone() } else { v.text.clone() }).unwrap_or_default();
            s(vm, &t)
        }
        "length" => vm.heap.view(this).map(|v| v.text.encode_utf16().count() as u64).unwrap_or(0),
        "setTextColor" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.text_color = Some(c.int(0) as u32);
            }
            vm.fw.ui_dirty = true;
            0
        }
        "setTextSize" => {
            let size = if c.param_count() == 2 { c.float(1) } else { c.float(0) };
            if let Some(v) = vm.heap.view_mut(this) {
                v.text_size = size;
            }
            vm.fw.ui_dirty = true;
            0
        }
        "setTextAppearance" | "setTypeface" | "setAllCaps" | "setSingleLine" | "setMaxLines" | "setLines" | "setMinLines" => 0,
        "setGravity" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.gravity = c.int(0) as u32;
            }
            vm.fw.ui_dirty = true;
            0
        }
        "setBackgroundColor" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.bg = Some(c.int(0) as u32);
            }
            vm.fw.ui_dirty = true;
            0
        }
        "setBackgroundResource" | "setBackground" | "setBackgroundDrawable" => {
            if n == "setBackgroundResource" {
                let p = views::resolve_paint(&vm.fw, super::binxml::TYPE_REFERENCE, c.int(0) as u32, 0);
                if let Some(v) = vm.heap.view_mut(this) {
                    v.bg = p.color.or(v.bg);
                    if p.image.is_some() {
                        v.bg_image = p.image;
                    }
                    if p.radius > 0.0 {
                        v.radius = p.radius;
                    }
                }
            }
            vm.fw.ui_dirty = true;
            0
        }
        "setImageResource" | "setImageDrawable" | "setImageURI" | "setImageBitmap" => {
            if n == "setImageResource" {
                let path = vm.fw.res.file_path(c.int(0) as u32, true);
                if let Some(v) = vm.heap.view_mut(this) {
                    v.image = path;
                }
            }
            vm.fw.ui_dirty = true;
            0
        }
        "setVisibility" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.visibility = c.int(0);
            }
            vm.fw.ui_dirty = true;
            0
        }
        "getVisibility" => vm.heap.view(this).map(|v| v.visibility as u32 as u64).unwrap_or(0),
        "setEnabled" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.enabled = c.int(0) != 0;
            }
            vm.fw.ui_dirty = true;
            0
        }
        "isEnabled" => vm.heap.view(this).map(|v| v.enabled as u64).unwrap_or(1),
        "setClickable" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.clickable = c.int(0) != 0;
            }
            0
        }
        "isClickable" => vm.heap.view(this).map(|v| v.clickable as u64).unwrap_or(0),
        "setChecked" | "setSelected" | "setPressed" => {
            let value = c.int(0) != 0;
            let listener = {
                let Some(v) = vm.heap.view_mut(this) else { return Ok(Some(0)) };
                if n == "setChecked" {
                    v.checked = value;
                }
                v.on_checked
            };
            vm.fw.ui_dirty = true;
            if n == "setChecked" && listener != 0 {
                vm.call_virtual(listener, "onCheckedChanged(Landroid/widget/CompoundButton;Z)V", &[this, value as u32])?;
            }
            0
        }
        "isChecked" | "isSelected" | "isPressed" => vm.heap.view(this).map(|v| v.checked as u64).unwrap_or(0),
        "toggle" => {
            let (now, listener) = {
                let Some(v) = vm.heap.view_mut(this) else { return Ok(Some(0)) };
                v.checked = !v.checked;
                (v.checked, v.on_checked)
            };
            vm.fw.ui_dirty = true;
            if listener != 0 {
                vm.call_virtual(listener, "onCheckedChanged(Landroid/widget/CompoundButton;Z)V", &[this, now as u32])?;
            }
            0
        }
        "setId" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.id = c.int(0);
            }
            0
        }
        "getId" => vm.heap.view(this).map(|v| v.id as u32 as u64).unwrap_or(0),
        "findViewById" | "requireViewById" => {
            let found = views::find_by_id(vm, this, c.int(0));
            if found == 0 && n == "requireViewById" {
                return Err(vm.throw_new("Ljava/lang/IllegalArgumentException;", "id not found"));
            }
            found as u64
        }
        "addView" => {
            let child = c.obj(0);
            let index = if c.param_count() >= 2 && c.param_char(1) == b'I' { Some(c.int(1)) } else { None };
            views::add_child(vm, this, child);
            if let Some(i) = index {
                if let Some(v) = vm.heap.view_mut(this) {
                    v.children.retain(|&x| x != child);
                    let at = (i.max(0) as usize).min(v.children.len());
                    v.children.insert(at, child);
                }
            }
            if let Some(lp_i) = c.param_types().iter().position(|t| t.ends_with("LayoutParams;")) {
                apply_layout_params(vm, child, c.obj(lp_i));
            }
            0
        }
        "removeView" | "removeViewAt" | "removeViewInLayout" => {
            let child = if n == "removeViewAt" {
                vm.heap.view(this).and_then(|v| v.children.get(c.int(0) as usize).copied()).unwrap_or(0)
            } else {
                c.obj(0)
            };
            if let Some(v) = vm.heap.view_mut(this) {
                v.children.retain(|&x| x != child);
            }
            if let Some(ch) = vm.heap.view_mut(child) {
                ch.parent = 0;
            }
            vm.fw.ui_dirty = true;
            0
        }
        "removeAllViews" | "removeAllViewsInLayout" => {
            let kids = vm.heap.view(this).map(|v| v.children.clone()).unwrap_or_default();
            if let Some(v) = vm.heap.view_mut(this) {
                v.children.clear();
            }
            for k in kids {
                if let Some(ch) = vm.heap.view_mut(k) {
                    ch.parent = 0;
                }
            }
            vm.fw.ui_dirty = true;
            0
        }
        "getChildCount" => vm.heap.view(this).map(|v| v.children.len() as u64).unwrap_or(0),
        "getChildAt" => vm.heap.view(this).and_then(|v| v.children.get(c.int(0) as usize).copied()).unwrap_or(0) as u64,
        "indexOfChild" => {
            let child = c.obj(0);
            vm.heap.view(this).and_then(|v| v.children.iter().position(|&x| x == child)).map(|i| i as u64).unwrap_or(-1i32 as u32 as u64)
        }
        "setOrientation" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.vertical = c.int(0) == 1;
            }
            vm.fw.ui_dirty = true;
            0
        }
        "setLayoutParams" => {
            apply_layout_params(vm, this, c.obj(0));
            0
        }
        "getLayoutParams" => layout_params_of(vm, this) as u64,
        "setPadding" | "setPaddingRelative" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.padding = [c.int(0) as f32, c.int(1) as f32, c.int(2) as f32, c.int(3) as f32];
            }
            vm.fw.ui_dirty = true;
            0
        }
        "setAlpha" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.alpha = c.float(0);
            }
            vm.fw.ui_dirty = true;
            0
        }
        "getAlpha" => vm.heap.view(this).map(|v| v.alpha.to_bits() as u64).unwrap_or(1f32.to_bits() as u64),
        "setTag" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.tag = c.obj(c.param_count() - 1);
            }
            0
        }
        "getTag" => vm.heap.view(this).map(|v| v.tag as u64).unwrap_or(0),
        "getContext" | "getRootView" => {
            if n == "getRootView" {
                let mut cur = this;
                for _ in 0..64 {
                    let p = vm.heap.view(cur).map(|v| v.parent).unwrap_or(0);
                    if p == 0 {
                        break;
                    }
                    cur = p;
                }
                cur as u64
            } else {
                let top = vm.fw.top_activity();
                if top != 0 { top as u64 } else { vm.fw.app_obj as u64 }
            }
        }
        "getParent" => vm.heap.view(this).map(|v| v.parent as u64).unwrap_or(0),
        "post" | "postDelayed" => {
            let delay = if n == "postDelayed" { c.long(1) as f64 } else { 0.0 };
            vm.fw.post(c.obj(0), delay, this, "run()V");
            1
        }
        "postInvalidate" | "postInvalidateDelayed" | "invalidate" | "requestLayout" | "forceLayout" | "requestFocus" | "clearFocus"
        | "bringToFront" | "setWillNotDraw" | "setFocusable" | "setFocusableInTouchMode" | "setSoundEffectsEnabled" | "setLongClickable"
        | "setClipToPadding" | "setClipChildren" | "setFitsSystemWindows" | "setScrollBarStyle" | "setOverScrollMode" | "setNestedScrollingEnabled" => 0,
        "performClick" => {
            let listener = vm.heap.view(this).map(|v| v.on_click).unwrap_or(0);
            if listener != 0 {
                vm.call_virtual(listener, "onClick(Landroid/view/View;)V", &[this])?;
                1
            } else {
                0
            }
        }
        "callOnClick" => {
            let listener = vm.heap.view(this).map(|v| v.on_click).unwrap_or(0);
            if listener != 0 {
                vm.call_virtual(listener, "onClick(Landroid/view/View;)V", &[this])?;
            }
            (listener != 0) as u64
        }
        "setProgress" | "setMax" | "setMin" => {
            let listener = {
                let Some(v) = vm.heap.view_mut(this) else { return Ok(Some(0)) };
                match n {
                    "setMax" => v.max = c.int(0),
                    "setMin" => {}
                    _ => v.progress = c.int(0),
                }
                v.on_seek
            };
            vm.fw.ui_dirty = true;
            if n == "setProgress" && listener != 0 {
                vm.call_virtual(listener, "onProgressChanged(Landroid/widget/SeekBar;ZI)V", &[this, c.int(0) as u32, 1])?;
            }
            0
        }
        "getProgress" => vm.heap.view(this).map(|v| v.progress as u32 as u64).unwrap_or(0),
        "getMax" => vm.heap.view(this).map(|v| v.max as u32 as u64).unwrap_or(100),
        "setAdapter" => {
            if let Some(v) = vm.heap.view_mut(this) {
                v.adapter = c.obj(0);
            }
            vm.fw.adapters.retain(|a| a.0 != this);
            vm.fw.adapters.push((this, c.obj(0)));
            vm.fw.ui_dirty = true;
            0
        }
        "getAdapter" | "getCount" => {
            if n == "getCount" {
                let a = vm.heap.view(this).map(|v| v.adapter).unwrap_or(0);
                if a == 0 {
                    0
                } else {
                    vm.call_virtual(a, "getCount()I", &[])?
                }
            } else {
                vm.heap.view(this).map(|v| v.adapter as u64).unwrap_or(0)
            }
        }
        "setSelection" => {
            let listener = {
                let Some(v) = vm.heap.view_mut(this) else { return Ok(Some(0)) };
                v.selection = c.int(0);
                v.on_item_selected
            };
            vm.fw.ui_dirty = true;
            if listener != 0 {
                vm.call_virtual(listener, "onItemSelected(Landroid/widget/AdapterView;Landroid/view/View;IJ)V", &[this, 0, c.int(0) as u32, 0, 0])?;
            }
            0
        }
        "getSelectedItemPosition" => vm.heap.view(this).map(|v| v.selection as u32 as u64).unwrap_or(0),
        "loadUrl" | "loadData" | "loadDataWithBaseURL" => {
            let text = vm.str_of(c.obj(0))?;
            let bundled = if n == "loadUrl" && (text.contains("://localhost") || text.starts_with("capacitor://") || text.starts_with("file:///android_asset/")) {
                let path = text.strip_prefix("file:///android_asset/").map(|rest| format!("assets/{rest}")).unwrap_or_else(|| "assets/public/index.html".into());
                vm.fw.read_file(&path).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default()
            } else {
                String::new()
            };
            if let Some(v) = vm.heap.view_mut(this) {
                if n == "loadUrl" {
                    v.url = text;
                    if !bundled.is_empty() {
                        v.html = bundled;
                    }
                } else {
                    v.html = text;
                }
            }
            vm.fw.ui_dirty = true;
            0
        }
        "getUrl" => {
            let u = vm.heap.view(this).map(|v| v.url.clone()).unwrap_or_default();
            s(vm, &u)
        }
        "evaluateJavascript" => 0,
        "toString" => {
            let k = kind.unwrap_or(ViewKind::View);
            let t = format!("{}@{:x}", k.as_str(), this);
            s(vm, &t)
        }
        _ => return Ok(None),
    };
    Ok(Some(r))
}

fn apply_layout_params(vm: &mut Vm, view: u32, lp: u32) {
    if view == 0 || lp == 0 {
        return;
    }
    let w = vm.heap.field(lp, "$w") as u32 as i32;
    let h = vm.heap.field(lp, "$h") as u32 as i32;
    let weight = f32::from_bits(vm.heap.field(lp, "$wt") as u32);
    let margins = [
        vm.heap.field(lp, "$ml") as u32 as i32 as f32,
        vm.heap.field(lp, "$mt") as u32 as i32 as f32,
        vm.heap.field(lp, "$mr") as u32 as i32 as f32,
        vm.heap.field(lp, "$mb") as u32 as i32 as f32,
    ];
    if let Some(v) = vm.heap.view_mut(view) {
        if w != 0 {
            v.width = w as f32;
        }
        if h != 0 {
            v.height = h as f32;
        }
        if weight != 0.0 {
            v.weight = weight;
        }
        if margins.iter().any(|m| *m != 0.0) {
            v.margin = margins;
        }
    }
    vm.fw.ui_dirty = true;
}

fn layout_params_of(vm: &mut Vm, view: u32) -> u32 {
    let (w, h) = vm.heap.view(view).map(|v| (v.width as i32, v.height as i32)).unwrap_or((-2, -2));
    let o = vm.heap.new_obj("Landroid/view/ViewGroup$LayoutParams;");
    vm.heap.set_field(o, Rc::from("$w"), w as u32 as u64);
    vm.heap.set_field(o, Rc::from("$h"), h as u32 as u64);
    o
}

pub fn init_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let class = c.class.clone();
    let this = c.this();
    if vm.is_assignable(&class, "Landroid/view/View;") {
        views::ensure_view(vm, this);
        return Ok(Some(0));
    }
    if class.ends_with("LayoutParams;") {
        let (w, h) = if c.param_count() >= 2 && c.param_char(0) == b'I' { (c.int(0), c.int(1)) } else { (-1, -2) };
        vm.heap.set_field(this, Rc::from("$w"), w as u32 as u64);
        vm.heap.set_field(this, Rc::from("$h"), h as u32 as u64);
        return Ok(Some(0));
    }
    if vm.is_assignable(&class, "Landroid/os/CountDownTimer;") || &*class == "Landroid/os/CountDownTimer;" {
        vm.heap.set_field(this, Rc::from("$total"), c.long(0) as u64);
        vm.heap.set_field(this, Rc::from("$interval"), if c.param_count() > 1 { c.long(1) as u64 } else { 1000 });
        return Ok(Some(0));
    }
    Ok(None)
}

fn clear_children(vm: &mut Vm, parent: u32) {
    let kids = vm.heap.view(parent).map(|n| n.children.clone()).unwrap_or_default();
    if let Some(n) = vm.heap.view_mut(parent) {
        n.children.clear();
    }
    for k in kids {
        if let Some(c) = vm.heap.view_mut(k) {
            if c.parent == parent {
                c.parent = 0;
            }
        }
    }
}

fn commit_tx(vm: &mut Vm, tx: u32) -> VmResult<()> {
    let host = vm.heap.field(tx, "$host") as u32;
    let ops = vm.fw.frag_ops.iter_mut().find(|(id, _)| *id == tx).map(|(_, ops)| std::mem::take(ops)).unwrap_or_default();
    let content = vm.fw.activities.iter().find(|a| a.obj == host).map(|a| a.content).unwrap_or(0);
    for (kind, container_id, frag) in ops {
        if frag == 0 {
            continue;
        }
        let mut parent = if container_id == 0 || content == 0 { content } else { views::find_by_id(vm, content, container_id) };
        if parent == 0 {
            parent = content;
        }
        if kind == 1 && parent != 0 {
            clear_children(vm, parent);
        }
        vm.heap.set_field(frag, Rc::from("$host"), host as u64);
        vm.call_virtual(frag, "onAttach(Landroid/app/Activity;)V", &[host])?;
        vm.call_virtual(frag, "onAttach(Landroid/content/Context;)V", &[host])?;
        vm.call_virtual(frag, "onCreate(Landroid/os/Bundle;)V", &[0])?;
        let inflater = framework::inflater(vm) as u32;
        let view = vm.call_virtual(
            frag,
            "onCreateView(Landroid/view/LayoutInflater;Landroid/view/ViewGroup;Landroid/os/Bundle;)Landroid/view/View;",
            &[inflater, parent, 0],
        )? as u32;
        if view != 0 {
            vm.heap.set_field(frag, Rc::from("$view"), view as u64);
            if parent != 0 {
                views::add_child(vm, parent, view);
            }
        }
        vm.call_virtual(frag, "onViewCreated(Landroid/view/View;Landroid/os/Bundle;)V", &[view, 0])?;
        vm.call_virtual(frag, "onActivityCreated(Landroid/os/Bundle;)V", &[0])?;
        vm.call_virtual(frag, "onStart()V", &[])?;
        vm.call_virtual(frag, "onResume()V", &[])?;
    }
    vm.fw.ui_dirty = true;
    Ok(())
}

pub fn other_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let class = &*c.class;
    let n = &*c.name;
    let this = c.this();
    if class.ends_with("FragmentManager;") && !c.is_static {
        return Ok(Some(match n {
            "beginTransaction" => {
                let tx = vm.heap.new_obj("Landroidx/fragment/app/FragmentTransaction;");
                vm.heap.set_field(tx, Rc::from("$host"), vm.heap.field(this, "$host"));
                vm.fw.frag_ops.push((tx, Vec::new()));
                tx as u64
            }
            "findFragmentById" | "findFragmentByTag" => 0,
            "executePendingTransactions" => 1,
            _ => return Ok(None),
        }));
    }
    if class.ends_with("FragmentTransaction;") && !c.is_static {
        return Ok(Some(match n {
            "replace" | "add" => {
                let (id, frag) = if c.param_char(0) == b'I' { (c.int(0), c.obj(1)) } else { (0, c.obj(0)) };
                let kind = if n == "replace" { 1u8 } else { 0 };
                if let Some((_, ops)) = vm.fw.frag_ops.iter_mut().find(|(id, _)| *id == this) {
                    ops.push((kind, id, frag));
                }
                this as u64
            }
            "remove" => this as u64,
            "addToBackStack" | "setReorderingAllowed" | "setCustomAnimations" | "attach" | "detach" | "hide" | "show" | "setPrimaryNavigationFragment" => this as u64,
            "commit" | "commitNow" | "commitAllowingStateLoss" | "commitNowAllowingStateLoss" => {
                commit_tx(vm, this)?;
                if n.contains("Now") { 0 } else { 1 }
            }
            "isEmpty" => 0,
            _ => return Ok(None),
        }));
    }
    if class.ends_with("ActivityResultLauncher;") && n == "launch" {
        let arg = c.obj(0);
        if matches!(vm.heap.get(arg).map(|o| &o.native), Some(Native::Intent(_))) {
            vm.fw.pending.push(framework::Pending::Start { intent: arg, request: 1, from: vm.fw.top_activity() });
        }
        return Ok(Some(0));
    }
    if class.ends_with("LayoutParams;") {
        return Ok(Some(match n {
            "setMargins" | "setMarginsRelative" => {
                vm.heap.set_field(this, Rc::from("$ml"), c.int(0) as u32 as u64);
                vm.heap.set_field(this, Rc::from("$mt"), c.int(1) as u32 as u64);
                vm.heap.set_field(this, Rc::from("$mr"), c.int(2) as u32 as u64);
                vm.heap.set_field(this, Rc::from("$mb"), c.int(3) as u32 as u64);
                0
            }
            "<init>" => 0,
            _ => return Ok(None),
        }));
    }
    if class.contains("LiveData") {
        return Ok(Some(match n {
            "<init>" => 0,
            "setValue" | "postValue" => {
                vm.heap.set_field(this, Rc::from("$v"), c.obj(0) as u64);
                let obs: Vec<(u32, u32)> = vm.fw.live_data.iter().copied().filter(|(ld, _)| *ld == this).collect();
                for (_, ob) in obs {
                    vm.call_virtual(ob, "onChanged(Ljava/lang/Object;)V", &[c.obj(0)])?;
                }
                vm.fw.ui_dirty = true;
                0
            }
            "getValue" => vm.heap.field(this, "$v"),
            "observe" | "observeForever" => {
                let ob = c.obj(c.param_count() - 1);
                vm.fw.live_data.push((this, ob));
                let v = vm.heap.field(this, "$v") as u32;
                if v != 0 {
                    vm.call_virtual(ob, "onChanged(Ljava/lang/Object;)V", &[v])?;
                }
                0
            }
            "removeObserver" | "removeObservers" => {
                let ob = c.obj(c.param_count().saturating_sub(1));
                vm.fw.live_data.retain(|(ld, o)| !(*ld == this && (n == "removeObservers" || *o == ob)));
                0
            }
            "hasObservers" => vm.fw.live_data.iter().any(|(ld, _)| *ld == this) as u64,
            _ => return Ok(None),
        }));
    }
    if class.ends_with("ViewModelProvider;") || class.ends_with("ViewModelProvider;") {
        return Ok(Some(match n {
            "<init>" => 0,
            "get" => {
                let cls = match vm.heap.get(c.obj(c.param_count() - 1)).map(|o| &o.native) {
                    Some(Native::Class(name)) => name.clone(),
                    _ => return Ok(Some(0)),
                };
                if let Some((_, _, obj)) = vm.fw.view_models.iter().find(|(_, c2, _)| c2.as_ref() == cls.as_ref()) {
                    return Ok(Some(*obj as u64));
                }
                let obj = if vm.is_app_class(&cls) { vm.construct(&cls, "<init>()V", &[])? } else { vm.heap.new_obj(&cls) };
                vm.fw.view_models.push((this, cls, obj));
                obj as u64
            }
            _ => return Ok(None),
        }));
    }
    if class.ends_with("Fragment;") && !c.is_static {
        return Ok(Some(match n {
            "<init>" | "onCreate" | "onCreateView" | "onViewCreated" | "onStart" | "onResume" | "onPause" | "onStop" | "onDestroy" | "onDestroyView" => 0,
            "getView" => vm.heap.field(this, "$view"),
            "getContext" | "getActivity" | "requireContext" | "requireActivity" => vm.fw.top_activity() as u64,
            "getString" => framework::get_string(vm, c.int(0) as u32, if c.param_count() > 1 { c.obj(1) } else { 0 })?,
            "getLayoutInflater" => framework::inflater(vm),
            "getArguments" => vm.heap.field(this, "$args"),
            "setArguments" => {
                vm.heap.set_field(this, Rc::from("$args"), c.obj(0) as u64);
                0
            }
            _ => return Ok(None),
        }));
    }
    Ok(None)
}

pub fn static_call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let class = &*c.class;
    if class == "Lkotlin/jvm/internal/Intrinsics;" || class.starts_with("Lkotlin/jvm/internal/") {
        return Ok(Some(match &*c.name {
            "checkNotNull" | "checkNotNullParameter" | "checkNotNullExpressionValue" | "checkParameterIsNotNull" | "checkExpressionValueIsNotNull"
            | "checkReturnedValueIsNotNull" | "checkFieldIsNotNull" => {
                if c.obj(0) == 0 {
                    let msg = if c.param_count() > 1 { vm.str_of(c.obj(1)).unwrap_or_default() } else { String::new() };
                    return Err(vm.npe(&msg));
                }
                c.obj(0) as u64
            }
            "throwNpe" | "throwJavaNpe" => return Err(vm.npe("null")),
            "areEqual" => super::jutil::fast_equals(vm, c.obj(0), c.obj(1))? as u64,
            _ => 0,
        }));
    }
    Ok(None)
}
