//! View tree: node model, widget kinds, layout inflation from binary XML, and
//! JSON export for the browser renderer.

use std::fmt::Write as _;
use std::rc::Rc;

use super::arsc::{EntryValue, format_value};
use super::binxml::{
    TYPE_ATTRIBUTE, TYPE_DIMENSION, TYPE_FLOAT, TYPE_INT_BOOLEAN, TYPE_INT_DEC, TYPE_INT_HEX, TYPE_REFERENCE, TYPE_STRING, XmlAttr,
    XmlElement, dimension_to_dp, parse_axml,
};
use super::framework::FwState;
use super::heap::Native;
use super::vm::{Flow, Vm, VmResult};

pub const MATCH: f32 = -1.0;
pub const WRAP: f32 = -2.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ViewKind {
    View,
    Text,
    Button,
    Edit,
    Check,
    Switch,
    Radio,
    Image,
    ImageButton,
    Progress,
    Seek,
    Linear,
    Frame,
    Relative,
    Constraint,
    Scroll,
    HScroll,
    Toolbar,
    List,
    Spinner,
    Web,
    Space,
}

impl ViewKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ViewKind::View => "view",
            ViewKind::Text => "text",
            ViewKind::Button => "button",
            ViewKind::Edit => "edit",
            ViewKind::Check => "check",
            ViewKind::Switch => "switch",
            ViewKind::Radio => "radio",
            ViewKind::Image => "image",
            ViewKind::ImageButton => "imagebutton",
            ViewKind::Progress => "progress",
            ViewKind::Seek => "seek",
            ViewKind::Linear => "linear",
            ViewKind::Frame => "frame",
            ViewKind::Relative => "relative",
            ViewKind::Constraint => "constraint",
            ViewKind::Scroll => "scroll",
            ViewKind::HScroll => "hscroll",
            ViewKind::Toolbar => "toolbar",
            ViewKind::List => "list",
            ViewKind::Spinner => "spinner",
            ViewKind::Web => "web",
            ViewKind::Space => "space",
        }
    }

    pub fn is_compound(self) -> bool {
        matches!(self, ViewKind::Check | ViewKind::Switch | ViewKind::Radio)
    }

    pub fn is_text(self) -> bool {
        matches!(self, ViewKind::Text | ViewKind::Button | ViewKind::Edit | ViewKind::Check | ViewKind::Switch | ViewKind::Radio)
    }
}

#[derive(Debug, Clone)]
pub struct ViewNode {
    pub kind: ViewKind,
    pub id: i32,
    pub text: String,
    pub hint: String,
    pub text_color: Option<u32>,
    pub text_size: f32,
    pub text_style: u32,
    pub bg: Option<u32>,
    pub bg_image: Option<String>,
    pub radius: f32,
    pub stroke: Option<(f32, u32)>,
    pub image: Option<String>,
    pub vertical: bool,
    pub gravity: u32,
    pub layout_gravity: u32,
    pub padding: [f32; 4],
    pub margin: [f32; 4],
    pub width: f32,
    pub height: f32,
    pub weight: f32,
    pub visibility: i32,
    pub enabled: bool,
    pub checked: bool,
    pub clickable: bool,
    pub password: bool,
    pub multiline: bool,
    pub progress: i32,
    pub max: i32,
    pub alpha: f32,
    pub elevation: f32,
    pub rules: Vec<(u8, i32, u8)>,
    pub hbias: f32,
    pub vbias: f32,
    pub children: Vec<u32>,
    pub parent: u32,
    pub on_click: u32,
    pub on_long_click: u32,
    pub on_checked: u32,
    pub on_item_click: u32,
    pub on_item_selected: u32,
    pub on_seek: u32,
    pub watchers: Vec<u32>,
    pub xml_onclick: Option<String>,
    pub adapter: u32,
    pub selection: i32,
    pub tag: u32,
    pub title: String,
    pub url: String,
    pub html: String,
}

impl ViewNode {
    pub fn new(kind: ViewKind) -> ViewNode {
        ViewNode {
            kind,
            id: -1,
            text: String::new(),
            hint: String::new(),
            text_color: None,
            text_size: 14.0,
            text_style: 0,
            bg: None,
            bg_image: None,
            radius: 0.0,
            stroke: None,
            image: None,
            vertical: matches!(kind, ViewKind::List | ViewKind::Scroll),
            gravity: 0,
            layout_gravity: 0,
            padding: [0.0; 4],
            margin: [0.0; 4],
            width: WRAP,
            height: WRAP,
            weight: 0.0,
            visibility: 0,
            enabled: true,
            checked: false,
            clickable: matches!(kind, ViewKind::Button | ViewKind::ImageButton | ViewKind::Check | ViewKind::Switch | ViewKind::Radio),
            password: false,
            multiline: false,
            progress: 0,
            max: 100,
            alpha: 1.0,
            elevation: 0.0,
            rules: Vec::new(),
            hbias: 0.5,
            vbias: 0.5,
            children: Vec::new(),
            parent: 0,
            on_click: 0,
            on_long_click: 0,
            on_checked: 0,
            on_item_click: 0,
            on_item_selected: 0,
            on_seek: 0,
            watchers: Vec::new(),
            xml_onclick: None,
            adapter: 0,
            selection: 0,
            tag: 0,
            title: String::new(),
            url: String::new(),
            html: String::new(),
        }
    }
}

const KIND_BASES: &[(&str, ViewKind)] = &[
    ("Landroid/widget/EditText;", ViewKind::Edit),
    ("Landroid/widget/Switch;", ViewKind::Switch),
    ("Landroidx/appcompat/widget/SwitchCompat;", ViewKind::Switch),
    ("Landroid/widget/RadioButton;", ViewKind::Radio),
    ("Landroid/widget/CompoundButton;", ViewKind::Check),
    ("Landroid/widget/Button;", ViewKind::Button),
    ("Landroid/widget/TextView;", ViewKind::Text),
    ("Landroid/widget/ImageButton;", ViewKind::ImageButton),
    ("Landroid/widget/ImageView;", ViewKind::Image),
    ("Landroid/widget/SeekBar;", ViewKind::Seek),
    ("Lcom/google/android/material/slider/Slider;", ViewKind::Seek),
    ("Landroid/widget/ProgressBar;", ViewKind::Progress),
    ("Landroid/widget/HorizontalScrollView;", ViewKind::HScroll),
    ("Landroid/widget/ScrollView;", ViewKind::Scroll),
    ("Landroidx/core/widget/NestedScrollView;", ViewKind::Scroll),
    ("Landroid/widget/Toolbar;", ViewKind::Toolbar),
    ("Landroidx/appcompat/widget/Toolbar;", ViewKind::Toolbar),
    ("Landroidx/constraintlayout/widget/ConstraintLayout;", ViewKind::Constraint),
    ("Landroid/widget/RelativeLayout;", ViewKind::Relative),
    ("Landroid/widget/LinearLayout;", ViewKind::Linear),
    ("Landroidx/appcompat/widget/LinearLayoutCompat;", ViewKind::Linear),
    ("Landroid/widget/Spinner;", ViewKind::Spinner),
    ("Landroid/widget/ListView;", ViewKind::List),
    ("Landroid/widget/GridView;", ViewKind::List),
    ("Landroidx/recyclerview/widget/RecyclerView;", ViewKind::List),
    ("Landroid/webkit/WebView;", ViewKind::Web),
    ("Landroid/widget/Space;", ViewKind::Space),
    ("Landroid/view/ViewGroup;", ViewKind::Frame),
];

pub fn kind_for_class(vm: &Vm, class: &str) -> ViewKind {
    for (base, kind) in KIND_BASES {
        if vm.is_assignable(class, base) {
            return *kind;
        }
    }
    let simple = class.rsplit('/').next().unwrap_or(class).trim_end_matches(';');
    let guesses: &[(&str, ViewKind)] = &[
        ("EditText", ViewKind::Edit),
        ("Switch", ViewKind::Switch),
        ("CheckBox", ViewKind::Check),
        ("RadioButton", ViewKind::Radio),
        ("ImageButton", ViewKind::ImageButton),
        ("Button", ViewKind::Button),
        ("TextView", ViewKind::Text),
        ("ImageView", ViewKind::Image),
        ("ProgressBar", ViewKind::Progress),
        ("SeekBar", ViewKind::Seek),
        ("HorizontalScrollView", ViewKind::HScroll),
        ("ScrollView", ViewKind::Scroll),
        ("Toolbar", ViewKind::Toolbar),
        ("RecyclerView", ViewKind::List),
        ("ListView", ViewKind::List),
        ("LinearLayout", ViewKind::Linear),
        ("ConstraintLayout", ViewKind::Constraint),
        ("RelativeLayout", ViewKind::Relative),
        ("Layout", ViewKind::Frame),
        ("CardView", ViewKind::Frame),
        ("Group", ViewKind::Frame),
    ];
    for (suffix, kind) in guesses {
        if simple.ends_with(suffix) {
            return *kind;
        }
    }
    ViewKind::View
}

pub fn tag_to_class(tag: &str) -> String {
    if tag.contains('.') {
        return format!("L{};", tag.replace('.', "/"));
    }
    let pkg = match tag {
        "View" | "ViewGroup" | "ViewStub" | "SurfaceView" | "TextureView" => "android/view",
        "WebView" => "android/webkit",
        _ => "android/widget",
    };
    format!("L{pkg}/{tag};")
}

fn attr_text(fw: &FwState, a: &XmlAttr) -> Option<String> {
    match a.value.ty {
        TYPE_STRING => a.raw.clone(),
        TYPE_REFERENCE => fw.res.string(a.value.data),
        TYPE_ATTRIBUTE => None,
        _ => a.raw.clone().or_else(|| Some(format_value(a.value))),
    }
}

fn attr_dp(fw: &FwState, a: &XmlAttr) -> Option<f32> {
    match a.value.ty {
        TYPE_DIMENSION => Some(dimension_to_dp(a.value.data)),
        TYPE_REFERENCE => fw.res.dimen_dp(a.value.data),
        TYPE_INT_DEC | TYPE_INT_HEX => Some(a.value.data as i32 as f32),
        TYPE_FLOAT => Some(f32::from_bits(a.value.data)),
        _ => None,
    }
}

fn attr_size(fw: &FwState, a: &XmlAttr) -> f32 {
    match a.value.ty {
        TYPE_INT_DEC | TYPE_INT_HEX => match a.value.data as i32 {
            -1 => MATCH,
            -2 => WRAP,
            v => v as f32,
        },
        _ => attr_dp(fw, a).unwrap_or(WRAP),
    }
}

fn attr_int(a: &XmlAttr) -> i64 {
    a.value.data as i32 as i64
}

fn attr_bool(a: &XmlAttr) -> bool {
    if a.value.ty == TYPE_INT_BOOLEAN { a.value.data != 0 } else { a.raw.as_deref() == Some("true") }
}

#[derive(Default)]
pub struct Paint {
    pub color: Option<u32>,
    pub image: Option<String>,
    pub radius: f32,
    pub stroke: Option<(f32, u32)>,
}

pub fn theme_attr_color(_attr_id: u32) -> Option<u32> {
    Some(0xff67_50a4)
}

/// Resolves a color or drawable reference to something CSS can paint.
pub fn resolve_paint(fw: &FwState, ty: u8, data: u32, depth: u32) -> Paint {
    let mut p = Paint::default();
    if depth > 6 {
        return p;
    }
    if (0x1c..=0x1f).contains(&ty) {
        p.color = Some(data);
        return p;
    }
    if ty == TYPE_ATTRIBUTE {
        p.color = theme_attr_color(data);
        return p;
    }
    if ty != TYPE_REFERENCE || data == 0 {
        return p;
    }
    if let Some(c) = fw.res.color(data) {
        p.color = Some(c);
        return p;
    }
    let Some(path) = fw.res.file_path(data, true) else { return p };
    if !path.ends_with(".xml") {
        p.image = Some(path);
        return p;
    }
    let Some(xml) = fw.read_file(&path).and_then(|b| parse_axml(&b).ok()) else { return p };
    paint_from_xml(fw, &xml, &mut p, depth);
    p
}

fn paint_from_xml(fw: &FwState, el: &XmlElement, p: &mut Paint, depth: u32) {
    match el.name.as_str() {
        "shape" | "gradient" => {
            for c in &el.children {
                match c.name.as_str() {
                    "solid" => {
                        if let Some(a) = c.attr("color") {
                            p.color = resolve_paint(fw, a.value.ty, a.value.data, depth + 1).color;
                        }
                    }
                    "corners" => {
                        if let Some(r) = c.attr("radius").and_then(|a| attr_dp(fw, a)) {
                            p.radius = r;
                        }
                    }
                    "stroke" => {
                        let w = c.attr("width").and_then(|a| attr_dp(fw, a)).unwrap_or(1.0);
                        let col = c.attr("color").and_then(|a| resolve_paint(fw, a.value.ty, a.value.data, depth + 1).color);
                        if let Some(col) = col {
                            p.stroke = Some((w, col));
                        }
                    }
                    "gradient" => {
                        if p.color.is_none() {
                            if let Some(a) = c.attr("startColor") {
                                p.color = resolve_paint(fw, a.value.ty, a.value.data, depth + 1).color;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        "selector" => {
            let pick = el.children.iter().rev().find(|c| c.attrs.iter().all(|a| !a.name.starts_with("state_"))).or(el.children.last());
            if let Some(item) = pick {
                if let Some(a) = item.attr("color").or_else(|| item.attr("drawable")) {
                    *p = resolve_paint(fw, a.value.ty, a.value.data, depth + 1);
                } else if let Some(inner) = item.children.first() {
                    paint_from_xml(fw, inner, p, depth + 1);
                }
            }
        }
        "ripple" | "layer-list" | "inset" => {
            if let Some(item) = el.children.iter().find(|c| c.name == "item" && c.attr("id").is_none()).or(el.children.first()) {
                if let Some(a) = item.attr("drawable") {
                    *p = resolve_paint(fw, a.value.ty, a.value.data, depth + 1);
                } else if let Some(inner) = item.children.first() {
                    paint_from_xml(fw, inner, p, depth + 1);
                }
            }
            if let Some(a) = el.attr("color") {
                if p.color.is_none() && el.name != "ripple" {
                    p.color = resolve_paint(fw, a.value.ty, a.value.data, depth + 1).color;
                }
            }
        }
        "color" => {
            if let Some(a) = el.attr("color") {
                p.color = resolve_paint(fw, a.value.ty, a.value.data, depth + 1).color;
            }
        }
        "bitmap" => {
            if let Some(a) = el.attr("src") {
                *p = resolve_paint(fw, a.value.ty, a.value.data, depth + 1);
            }
        }
        _ => {}
    }
}

fn side_code(s: &str) -> u8 {
    match s {
        "Top" | "TopOf" | "Baseline" | "BaselineOf" => b't',
        "Bottom" | "BottomOf" => b'b',
        "Start" | "StartOf" | "Left" | "LeftOf" => b's',
        _ => b'e',
    }
}

pub fn apply_attrs(fw: &FwState, el: &XmlElement, n: &mut ViewNode) {
    for a in &el.attrs {
        let name = a.name.as_str();
        match name {
            "id" => n.id = a.value.data as i32,
            "layout_width" => n.width = attr_size(fw, a),
            "layout_height" => n.height = attr_size(fw, a),
            "layout_weight" => n.weight = if a.value.ty == TYPE_FLOAT { f32::from_bits(a.value.data) } else { attr_int(a) as f32 },
            "orientation" => n.vertical = attr_int(a) == 1,
            "gravity" => n.gravity = a.value.data,
            "layout_gravity" => n.layout_gravity = a.value.data,
            "text" => n.text = attr_text(fw, a).unwrap_or_default(),
            "hint" => n.hint = attr_text(fw, a).unwrap_or_default(),
            "title" => n.title = attr_text(fw, a).unwrap_or_default(),
            "textSize" => n.text_size = attr_dp(fw, a).unwrap_or(14.0),
            "textStyle" => n.text_style = a.value.data,
            "textColor" => n.text_color = resolve_paint(fw, a.value.ty, a.value.data, 0).color,
            "background" | "cardBackgroundColor" | "backgroundTint" => {
                let p = resolve_paint(fw, a.value.ty, a.value.data, 0);
                if p.color.is_some() || name == "background" {
                    n.bg = p.color.or(n.bg);
                }
                if p.image.is_some() {
                    n.bg_image = p.image;
                }
                if p.radius > 0.0 {
                    n.radius = p.radius;
                }
                if p.stroke.is_some() {
                    n.stroke = p.stroke;
                }
            }
            "cardCornerRadius" | "cornerRadius" => n.radius = attr_dp(fw, a).unwrap_or(0.0),
            "src" | "srcCompat" => n.image = resolve_paint(fw, a.value.ty, a.value.data, 0).image,
            "padding" => n.padding = [attr_dp(fw, a).unwrap_or(0.0); 4],
            "paddingHorizontal" => {
                let v = attr_dp(fw, a).unwrap_or(0.0);
                n.padding[0] = v;
                n.padding[2] = v;
            }
            "paddingVertical" => {
                let v = attr_dp(fw, a).unwrap_or(0.0);
                n.padding[1] = v;
                n.padding[3] = v;
            }
            "paddingLeft" | "paddingStart" => n.padding[0] = attr_dp(fw, a).unwrap_or(0.0),
            "paddingTop" => n.padding[1] = attr_dp(fw, a).unwrap_or(0.0),
            "paddingRight" | "paddingEnd" => n.padding[2] = attr_dp(fw, a).unwrap_or(0.0),
            "paddingBottom" => n.padding[3] = attr_dp(fw, a).unwrap_or(0.0),
            "layout_margin" => n.margin = [attr_dp(fw, a).unwrap_or(0.0); 4],
            "layout_marginHorizontal" => {
                let v = attr_dp(fw, a).unwrap_or(0.0);
                n.margin[0] = v;
                n.margin[2] = v;
            }
            "layout_marginVertical" => {
                let v = attr_dp(fw, a).unwrap_or(0.0);
                n.margin[1] = v;
                n.margin[3] = v;
            }
            "layout_marginLeft" | "layout_marginStart" => n.margin[0] = attr_dp(fw, a).unwrap_or(0.0),
            "layout_marginTop" => n.margin[1] = attr_dp(fw, a).unwrap_or(0.0),
            "layout_marginRight" | "layout_marginEnd" => n.margin[2] = attr_dp(fw, a).unwrap_or(0.0),
            "layout_marginBottom" => n.margin[3] = attr_dp(fw, a).unwrap_or(0.0),
            "visibility" => n.visibility = [0, 4, 8].get(a.value.data as usize).copied().unwrap_or(0),
            "enabled" => n.enabled = attr_bool(a),
            "checked" => n.checked = attr_bool(a),
            "clickable" => n.clickable = attr_bool(a),
            "onClick" => n.xml_onclick = a.raw.clone(),
            "inputType" => {
                let t = a.value.data;
                n.password = t & 0xfff == 0x81 || t & 0xfff == 0x12 || t & 0xfff == 0xe1;
                n.multiline = t & 0x20000 != 0;
            }
            "password" => n.password = attr_bool(a),
            "progress" | "value" => n.progress = attr_dp(fw, a).unwrap_or(0.0) as i32,
            "max" | "valueTo" => n.max = attr_dp(fw, a).unwrap_or(100.0) as i32,
            "alpha" => n.alpha = if a.value.ty == TYPE_FLOAT { f32::from_bits(a.value.data) } else { 1.0 },
            "elevation" | "cardElevation" => n.elevation = attr_dp(fw, a).unwrap_or(0.0),
            "layout_constraintHorizontal_bias" => n.hbias = f32::from_bits(a.value.data),
            "layout_constraintVertical_bias" => n.vbias = f32::from_bits(a.value.data),
            "layout_centerInParent" if attr_bool(a) => {
                n.rules.extend([(b's', 0, b's'), (b'e', 0, b'e'), (b't', 0, b't'), (b'b', 0, b'b')]);
            }
            "layout_centerHorizontal" if attr_bool(a) => n.rules.extend([(b's', 0, b's'), (b'e', 0, b'e')]),
            "layout_centerVertical" if attr_bool(a) => n.rules.extend([(b't', 0, b't'), (b'b', 0, b'b')]),
            "layout_alignParentTop" if attr_bool(a) => n.rules.push((b't', 0, b't')),
            "layout_alignParentBottom" if attr_bool(a) => n.rules.push((b'b', 0, b'b')),
            "layout_alignParentStart" | "layout_alignParentLeft" if attr_bool(a) => n.rules.push((b's', 0, b's')),
            "layout_alignParentEnd" | "layout_alignParentRight" if attr_bool(a) => n.rules.push((b'e', 0, b'e')),
            "layout_below" => n.rules.push((b't', a.value.data as i32, b'b')),
            "layout_above" => n.rules.push((b'b', a.value.data as i32, b't')),
            "layout_toEndOf" | "layout_toRightOf" => n.rules.push((b's', a.value.data as i32, b'e')),
            "layout_toStartOf" | "layout_toLeftOf" => n.rules.push((b'e', a.value.data as i32, b's')),
            "layout_alignTop" | "layout_alignBaseline" => n.rules.push((b't', a.value.data as i32, b't')),
            "layout_alignBottom" => n.rules.push((b'b', a.value.data as i32, b'b')),
            "layout_alignStart" | "layout_alignLeft" => n.rules.push((b's', a.value.data as i32, b's')),
            "layout_alignEnd" | "layout_alignRight" => n.rules.push((b'e', a.value.data as i32, b'e')),
            _ => {
                if let Some(rest) = name.strip_prefix("layout_constraint") {
                    if let Some((side, target)) = rest.split_once("_to") {
                        let t = if a.value.ty == TYPE_REFERENCE { a.value.data as i32 } else { 0 };
                        n.rules.push((side_code(side), t, side_code(target)));
                    }
                }
            }
        }
    }
    if n.kind == ViewKind::Toolbar && !n.title.is_empty() {
        n.text = n.title.clone();
    }
}

/// Inflates layout `layout_id`; returns the root view (or `parent` for a merge root).
pub fn inflate(vm: &mut Vm, layout_id: u32, parent: u32, attach: bool, ctx: u32) -> VmResult<u32> {
    let path = vm.fw.res.file_path(layout_id, false).ok_or_else(|| Flow::Fatal(format!("layout {layout_id:#x} not found")))?;
    let bytes = vm.fw.read_file(&path).ok_or_else(|| Flow::Fatal(format!("{path} missing from APK")))?;
    let xml = parse_axml(&bytes).map_err(|e| Flow::Fatal(format!("{path}: {e}")))?;
    if xml.name == "merge" {
        for c in &xml.children {
            for v in build(vm, c, ctx)? {
                add_child(vm, parent, v);
            }
        }
        return Ok(parent);
    }
    let views = build(vm, &xml, ctx)?;
    let root = views.first().copied().unwrap_or(0);
    if attach && parent != 0 && root != 0 {
        add_child(vm, parent, root);
    }
    Ok(root)
}

pub fn add_child(vm: &mut Vm, parent: u32, child: u32) {
    if parent == 0 || child == 0 {
        return;
    }
    if let Some(old) = vm.heap.view(child).map(|c| c.parent) {
        if old != 0 && old != parent {
            if let Some(p) = vm.heap.view_mut(old) {
                p.children.retain(|&c| c != child);
            }
        }
    }
    if let Some(c) = vm.heap.view_mut(child) {
        c.parent = parent;
    }
    if let Some(p) = vm.heap.view_mut(parent) {
        if !p.children.contains(&child) {
            p.children.push(child);
        }
    }
    vm.fw.ui_dirty = true;
}

/// Gives `obj` a native view node if it has none (used by View.<init>).
pub fn ensure_view(vm: &mut Vm, obj: u32) {
    if vm.heap.view(obj).is_some() {
        return;
    }
    let Some(class) = vm.heap.class_of(obj) else { return };
    let kind = kind_for_class(vm, &class);
    if let Some(o) = vm.heap.get_mut(obj) {
        o.native = Native::View(Box::new(ViewNode::new(kind)));
    }
}

pub fn new_view(vm: &mut Vm, class: &str) -> u32 {
    let kind = kind_for_class(vm, class);
    let mut node = ViewNode::new(kind);
    if kind == ViewKind::Web {
        node.width = MATCH;
        node.height = MATCH;
    }
    let c = vm.heap.intern_class(class);
    vm.heap.alloc(c, Native::View(Box::new(node)))
}

fn build(vm: &mut Vm, el: &XmlElement, ctx: u32) -> VmResult<Vec<u32>> {
    match el.name.as_str() {
        "requestFocus" | "tag" => return Ok(Vec::new()),
        "merge" => {
            let mut out = Vec::new();
            for c in &el.children {
                out.extend(build(vm, c, ctx)?);
            }
            return Ok(out);
        }
        "include" => {
            let Some(layout) = el.attr("layout").map(|a| a.value.data) else { return Ok(Vec::new()) };
            let v = inflate(vm, layout, 0, false, ctx)?;
            if v != 0 {
                let fw = std::mem::take(&mut vm.fw);
                if let Some(n) = vm.heap.view_mut(v) {
                    let mut over = ViewNode::new(n.kind);
                    apply_attrs(&fw, el, &mut over);
                    if over.id != -1 {
                        n.id = over.id;
                    }
                    if el.attr("layout_width").is_some() {
                        n.width = over.width;
                    }
                    if el.attr("layout_height").is_some() {
                        n.height = over.height;
                    }
                    if el.attr("visibility").is_some() {
                        n.visibility = over.visibility;
                    }
                }
                vm.fw = fw;
            }
            return Ok(vec![v]);
        }
        _ => {}
    }
    let class = match el.name.as_str() {
        "view" => el.attr_str("class").map(tag_to_class).unwrap_or_else(|| "Landroid/view/View;".into()),
        "fragment" | "androidx.fragment.app.FragmentContainerView" => "Landroid/widget/FrameLayout;".into(),
        n => tag_to_class(n),
    };
    let obj = if vm.is_app_class(&class) {
        let has_attrs_ctor = vm
            .classes
            .get(class.as_str())
            .is_some_and(|c| c.methods.iter().any(|m| &*m.key == "<init>(Landroid/content/Context;Landroid/util/AttributeSet;)V"));
        let o = if has_attrs_ctor {
            vm.construct(&class, "<init>(Landroid/content/Context;Landroid/util/AttributeSet;)V", &[ctx, 0])?
        } else {
            vm.construct(&class, "<init>(Landroid/content/Context;)V", &[ctx])?
        };
        ensure_view(vm, o);
        o
    } else {
        new_view(vm, &class)
    };
    let fw = std::mem::take(&mut vm.fw);
    if let Some(n) = vm.heap.view_mut(obj) {
        apply_attrs(&fw, el, n);
    }
    vm.fw = fw;
    for c in &el.children {
        for v in build(vm, c, ctx)? {
            add_child(vm, obj, v);
        }
    }
    Ok(vec![obj])
}

pub fn find_by_id(vm: &Vm, root: u32, id: i32) -> u32 {
    let Some(n) = vm.heap.view(root) else { return 0 };
    if n.id == id {
        return root;
    }
    for &c in &n.children {
        let r = find_by_id(vm, c, id);
        if r != 0 {
            return r;
        }
    }
    0
}

fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn json_string(s: &str) -> String {
    let mut o = String::new();
    json_str(&mut o, s);
    o
}

fn css_color(c: u32) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", (c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff, c >> 24)
}

fn num(v: f32) -> String {
    if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v:.2}") }
}

pub fn view_json(vm: &Vm, obj: u32, out: &mut String, depth: u32) {
    let Some(n) = vm.heap.view(obj) else {
        out.push_str("null");
        return;
    };
    let _ = write!(out, "{{\"h\":{obj},\"k\":\"{}\",\"id\":{}", n.kind.as_str(), n.id);
    if !n.text.is_empty() {
        out.push_str(",\"text\":");
        json_str(out, &n.text);
    }
    if !n.hint.is_empty() {
        out.push_str(",\"hint\":");
        json_str(out, &n.hint);
    }
    if let Some(c) = n.text_color {
        let _ = write!(out, ",\"tc\":\"{}\"", css_color(c));
    }
    if n.kind.is_text() || n.kind == ViewKind::Toolbar {
        let _ = write!(out, ",\"ts\":{},\"st\":{}", num(n.text_size), n.text_style);
    }
    if let Some(c) = n.bg {
        let _ = write!(out, ",\"bg\":\"{}\"", css_color(c));
    }
    if let Some(p) = &n.bg_image {
        out.push_str(",\"bgimg\":");
        json_str(out, p);
    }
    if n.radius > 0.0 {
        let _ = write!(out, ",\"rad\":{}", num(n.radius));
    }
    if let Some((w, c)) = n.stroke {
        let _ = write!(out, ",\"stroke\":[{},\"{}\"]", num(w), css_color(c));
    }
    if let Some(p) = &n.image {
        out.push_str(",\"img\":");
        json_str(out, p);
    }
    let _ = write!(
        out,
        ",\"v\":{},\"g\":{},\"lg\":{},\"w\":{},\"ht\":{},\"wt\":{},\"p\":[{},{},{},{}],\"m\":[{},{},{},{}]",
        n.vertical as u8,
        n.gravity,
        n.layout_gravity,
        num(n.width),
        num(n.height),
        num(n.weight),
        num(n.padding[0]),
        num(n.padding[1]),
        num(n.padding[2]),
        num(n.padding[3]),
        num(n.margin[0]),
        num(n.margin[1]),
        num(n.margin[2]),
        num(n.margin[3]),
    );
    if n.visibility != 0 {
        let _ = write!(out, ",\"vis\":{}", n.visibility);
    }
    if !n.enabled {
        out.push_str(",\"dis\":1");
    }
    if n.kind.is_compound() && n.checked {
        out.push_str(",\"ck\":1");
    }
    if n.clickable || n.on_click != 0 || n.xml_onclick.is_some() {
        out.push_str(",\"click\":1");
    }
    if n.password {
        out.push_str(",\"pw\":1");
    }
    if n.multiline {
        out.push_str(",\"ml\":1");
    }
    if matches!(n.kind, ViewKind::Progress | ViewKind::Seek) {
        let _ = write!(out, ",\"prog\":{},\"max\":{}", n.progress, n.max);
    }
    if n.kind == ViewKind::Spinner {
        let _ = write!(out, ",\"sel\":{}", n.selection);
    }
    if n.alpha < 1.0 {
        let _ = write!(out, ",\"alpha\":{}", num(n.alpha));
    }
    if n.elevation > 0.0 {
        let _ = write!(out, ",\"el\":{}", num(n.elevation));
    }
    if !n.url.is_empty() {
        out.push_str(",\"url\":");
        json_str(out, &n.url);
    }
    if !n.html.is_empty() {
        out.push_str(",\"html\":");
        json_str(out, &n.html);
    }
    if !n.rules.is_empty() {
        out.push_str(",\"cs\":[");
        for (i, (s, t, e)) in n.rules.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "[\"{}\",{},\"{}\"]", *s as char, t, *e as char);
        }
        let _ = write!(out, "],\"hb\":{},\"vb\":{}", num(n.hbias), num(n.vbias));
    }
    if !n.children.is_empty() && depth < 64 {
        out.push_str(",\"c\":[");
        for (i, &c) in n.children.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            view_json(vm, c, out, depth + 1);
        }
        out.push(']');
    }
    out.push('}');
}

pub fn class_simple_name(desc: &str) -> Rc<str> {
    Rc::from(desc.rsplit(['/', '$']).next().unwrap_or(desc).trim_end_matches(';'))
}

pub fn first_text(vm: &Vm, obj: u32) -> String {
    let Some(n) = vm.heap.view(obj) else { return String::new() };
    if !n.text.is_empty() {
        return n.text.clone();
    }
    for &c in &n.children {
        let t = first_text(vm, c);
        if !t.is_empty() {
            return t;
        }
    }
    String::new()
}

pub fn entry_is_layout(fw: &FwState, id: u32) -> bool {
    matches!(fw.res.entry(id), Some(EntryValue::Simple(_))) && fw.res.name_of(id).is_some_and(|(t, _)| t == "layout")
}
