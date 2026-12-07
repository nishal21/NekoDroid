//! Enough of Jetpack Compose to run a `setContent` lambda and keep the text
//! and layout slots it builds. This is not a recomposer.

use std::rc::Rc;

use super::framework::{self, res_string};
use super::native::{fatal_from, new_box, s, BoxKind};
use super::views::{self, MATCH};
use super::vm::{NativeCall, Vm, VmResult};

pub fn empty_slot(vm: &mut Vm) -> u32 {
    if vm.fw.compose_empty != 0 {
        return vm.fw.compose_empty;
    }
    let o = vm.heap.new_obj("Ljava/lang/Object;");
    vm.fw.compose_empty = o;
    o
}

pub fn call(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    if c.name.as_ref() == "collectAsState" || c.name.as_ref().starts_with("collectAsState") {
        return collect_flow(vm, c);
    }
    if let Some(v) = super::catalog::hook(vm, c)? {
        return Ok(Some(v));
    }
    if c.name.as_ref().starts_with("OutlinedTextField") || c.name.as_ref().starts_with("TextField") {
        open_slots(vm, c)?;
        text_field(vm, c);
        return Ok(Some(0));
    }
    let name = c.name.as_ref();
    if name == "<init>" && c.class.contains("ComposableLambdaImpl") {
        vm.heap.set_field(c.this(), Rc::from("$block"), c.obj(2) as u64);
        return Ok(Some(0));
    }
    if name == "invoke" && c.class.contains("ComposableLambdaImpl") {
        return Ok(Some(forward_lambda(vm, c)?));
    }
    if vm.fw.compose_parent != 0 && is_lazy_call(name) {
        open_slots(vm, c)?;
        return Ok(Some(0));
    }
    if vm.fw.compose_parent != 0 && is_screen_query(name) && c.ret_type().contains("Screen") {
        if vm.fw.compose_tab != 0 {
            return Ok(Some(vm.fw.compose_tab as u64));
        }
        return Ok(Some(screen_instance(vm) as u64));
    }
    if name == "setContent" && c.class.contains("/compose/") {
        draw_content(vm, c.obj(0), c.obj(1))?;
        return Ok(Some(0));
    }
    if !c.is_static && c.class.contains("Composer") {
        return Ok(Some(composer_call(vm, c)));
    }
    if !c.is_static && c.class.contains("SnapshotMutableState") && matches!(name, "getValue" | "component1" | "setValue" | "component2") {
        return Ok(Some(state_access(vm, c)));
    }
    if c.class.contains("/compose/") {
        if let Some(v) = compose_static(vm, c)? {
            return Ok(Some(v));
        }
    }
    Ok(None)
}

fn draw_content(vm: &mut Vm, activity: u32, lambda: u32) -> VmResult<()> {
    let column = views::new_view(vm, "Landroid/widget/LinearLayout;");
    if let Some(n) = vm.heap.view_mut(column) {
        n.vertical = true;
        n.width = MATCH;
        n.height = MATCH;
        n.padding = [16.0, 12.0, 16.0, 12.0];
    }
    framework::set_content(vm, activity, column);
    vm.fw.compose_parent = column;
    vm.fw.compose_activity = activity;
    vm.fw.compose_composer = composer(vm);
    let tabs = tab_classes(vm);
    if tabs.len() >= 2 {
        // The startup lambda walks every nested screen. The tab bar below draws one at a time.
        vm.fw.compose_nodes = 2001;
    }
    if let Err(err) = run_content(vm, lambda) {
        note(vm, err);
    }
    if tabs.len() >= 2 {
        install_tabs(vm, activity, &tabs);
    }
    Ok(())
}

fn composer(vm: &mut Vm) -> u32 {
    if vm.fw.compose_composer != 0 {
        return vm.fw.compose_composer;
    }
    let o = vm.heap.new_obj("Landroidx/compose/runtime/GapComposer;");
    vm.fw.compose_composer = o;
    o
}

fn composer_call(vm: &mut Vm, c: &NativeCall) -> u64 {
    let name = c.name.as_ref();
    if name == "consume" || name.starts_with("consume$") {
        return if vm.fw.compose_activity != 0 { vm.fw.compose_activity as u64 } else { vm.heap.new_obj("Landroid/content/Context;") as u64 };
    }
    if matches!(name, "rememberedValue" | "nextSlot" | "getCachedValue" | "getSlot") {
        return empty_slot(vm) as u64;
    }
    if name == "shouldExecute" || name == "getInserting" || name == "getDefaultsInvalid" {
        return 1;
    }
    if name.starts_with("changed") || name == "getSkipping" {
        return 0;
    }
    if c.ret_type().contains("Composer") {
        return c.this() as u64;
    }
    match c.ret_type().as_bytes().first() {
        Some(b'L') | Some(b'[') => empty_slot(vm) as u64,
        _ => 0,
    }
}

fn collect_flow(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let flow = c.obj(0);
    let value = if flow == 0 {
        0
    } else {
        match vm.call_virtual(flow, "getValue()Ljava/lang/Object;", &[]) {
            Ok(v) => v as u32,
            Err(_) => 0,
        }
    };
    let value = if value == 0 { new_box(vm, BoxKind::Bool, 0) } else { value };
    Ok(Some(state_of(vm, value) as u64))
}

fn state_access(vm: &mut Vm, c: &NativeCall) -> u64 {
    let this = c.this();
    if c.name.as_ref() == "setValue" || c.name.as_ref() == "component2" {
        vm.heap.set_field(this, Rc::from("$v"), c.obj(0) as u64);
        return 0;
    }
    vm.heap.field(this, "$v")
}

fn compose_static(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let name = c.name.as_ref();
    if name == "mutableStateOf" || name.starts_with("mutableStateOf$") {
        return Ok(Some(state_of(vm, c.obj(0)) as u64));
    }
    if name == "collectAsState" || name.starts_with("collectAsState") {
        return collect_flow(vm, c);
    }
    if name == "stringResource" || name.starts_with("stringResource") {
        let text = res_string(vm, c.int(0) as u32).unwrap_or_default();
        return Ok(Some(s(vm, &text)));
    }
    if is_effect(name) {
        return Ok(Some(0));
    }
    if is_text(name) {
        if let Some(text) = first_string(vm, c) {
            if !text.is_empty() {
                add_text(vm, &text);
            }
        }
        return Ok(Some(0));
    }
    if is_container(name) {
        open_slots(vm, c)?;
        return Ok(Some(0));
    }
    if name == "rememberComposableLambda" || name == "composableLambda" || name == "composableLambdaInstance" {
        let o = vm.heap.new_obj("Landroidx/compose/runtime/internal/ComposableLambdaImpl;");
        vm.heap.set_field(o, Rc::from("$block"), c.obj(1) as u64);
        return Ok(Some(o as u64));
    }
    if name == "m" && c.ret_type() == "Ljava/lang/String;" {
        let mut out = String::new();
        for i in 0..c.param_count() {
            match c.param_char(i) {
                b'L' | b'[' => {
                    if let Some(text) = vm.heap.str(c.obj(i)) {
                        out.push_str(&text);
                    }
                }
                b'I' | b'Z' | b'S' | b'B' => out.push_str(&c.int(i).to_string()),
                _ => {}
            }
        }
        return Ok(Some(s(vm, &out)));
    }
    // Theme wrappers and other composables return nothing and take a content lambda.
    if c.ret_type() == "V" && (0..c.param_count()).any(|i| c.param_char(i) == b'L' && slot_block(vm, c.obj(i)) != 0) {
        open_slots(vm, c)?;
        return Ok(Some(0));
    }
    Ok(None)
}

fn is_lazy_call(name: &str) -> bool {
    name.starts_with("LazyColumn")
        || name.starts_with("LazyRow")
        || name.starts_with("LazyVerticalGrid")
        || name == "item"
        || name.starts_with("item$")
        || name == "items"
        || name.starts_with("items$")
}

fn is_effect(name: &str) -> bool {
    name.starts_with("LaunchedEffect")
        || name.starts_with("DisposableEffect")
        || name.starts_with("SideEffect")
        || name.starts_with("produceState")
        || name.starts_with("rememberCoroutineScope")
}

fn is_text(name: &str) -> bool {
    stem(name, "Text") || stem(name, "BasicText")
}

fn is_button(name: &str) -> bool {
    stem(name, "Button")
        || stem(name, "TextButton")
        || stem(name, "OutlinedButton")
        || stem(name, "FilledTonalButton")
        || stem(name, "ElevatedButton")
        || stem(name, "IconButton")
        || stem(name, "FloatingActionButton")
        || stem(name, "ExtendedFloatingActionButton")
        || stem(name, "Tab")
        || stem(name, "NavigationBarItem")
        || stem(name, "NavigationRailItem")
        || stem(name, "FilterChip")
        || stem(name, "AssistChip")
        || stem(name, "InputChip")
        || stem(name, "SuggestionChip")
        || stem(name, "SegmentedButton")
}

fn find_click(vm: &mut Vm, c: &NativeCall) -> u32 {
    for i in 0..c.param_count() {
        if c.param_char(i) != b'L' {
            continue;
        }
        let obj = c.obj(i);
        let block = unwrap_block(vm, obj);
        if block != 0 && slot_block(vm, obj) == 0 && vm.has_app_method(block, "invoke()Ljava/lang/Object;") {
            return block;
        }
    }
    0
}

const TAB_CONTENT: &str = "Content(Landroidx/compose/runtime/Composer;I)V";

fn tab_classes(vm: &Vm) -> Vec<Rc<str>> {
    let mut found = Vec::new();
    for (name, cls) in &vm.classes {
        if name.contains('$') || !name.ends_with("Tab;") {
            continue;
        }
        let content = cls.methods.iter().any(|m| m.key.as_ref() == TAB_CONTENT && m.code.is_some());
        let named = cls.methods.iter().any(|m| m.key.as_ref() == "toString()Ljava/lang/String;" && m.code.is_some());
        if content && named {
            found.push(name.clone());
        }
    }
    found.sort_by(|a, b| tab_rank(a).cmp(&tab_rank(b)).then_with(|| a.cmp(b)));
    let main: Vec<Rc<str>> = found.iter().filter(|n| tab_rank(n) < 9).cloned().collect();
    if main.len() >= 2 { main } else { found }
}

fn tab_rank(name: &str) -> u8 {
    match name.rsplit(['/', '$']).next().unwrap_or(name).trim_end_matches(';') {
        "LibraryTab" => 0,
        "ExploreTab" => 1,
        "BookmarksTab" => 2,
        "CommunityTab" => 3,
        "ProfileTab" => 4,
        _ => 9,
    }
}

fn install_tabs(vm: &mut Vm, activity: u32, tabs: &[Rc<str>]) {
    let page = paper(vm);
    let tab_ink = if vm.fw.package == "moe.atsu" { 0xff_ca_c4_d0 } else { 0xff_49_45_4f };
    let bar_bg = if vm.fw.package == "moe.atsu" { 0xff_1c_1b_1f } else { 0xff_ff_fb_fe };
    let line = if vm.fw.package == "moe.atsu" { 0xff_3a_34_42 } else { 0xff_e7_e0_ec };
    let root = views::new_view(vm, "Landroid/widget/LinearLayout;");
    let pane = views::new_view(vm, "Landroid/widget/ScrollView;");
    let bar = views::new_view(vm, "Landroid/widget/LinearLayout;");
    if let Some(n) = vm.heap.view_mut(root) {
        n.vertical = true;
        n.width = MATCH;
        n.height = MATCH;
        n.bg = Some(page);
    }
    if let Some(n) = vm.heap.view_mut(pane) {
        n.vertical = true;
        n.width = MATCH;
        n.weight = 1.0;
        n.bg = Some(page);
        n.padding = [16.0, 12.0, 16.0, 12.0];
    }
    if let Some(n) = vm.heap.view_mut(bar) {
        n.vertical = false;
        n.width = MATCH;
        n.bg = Some(bar_bg);
        n.stroke = Some((1.0, line));
        n.padding = [4.0, 6.0, 4.0, 8.0];
    }
    views::add_child(vm, root, pane);
    for class in tabs {
        let obj = tab_instance(vm, class);
        let label = pretty_tab(class, &tab_label(vm, obj));
        let item = views::new_view(vm, "Landroid/widget/TextView;");
        if let Some(n) = vm.heap.view_mut(item) {
            n.text = label;
            n.text_size = 13.0;
            n.text_color = Some(tab_ink);
            n.gravity = 0x11;
            n.weight = 1.0;
            n.clickable = true;
            n.padding = [2.0, 10.0, 2.0, 10.0];
            n.xml_onclick = Some(format!("compose-tab:{class}"));
        }
        views::add_child(vm, bar, item);
    }
    views::add_child(vm, root, bar);
    framework::set_content(vm, activity, root);
    vm.fw.compose_pane = pane;
    vm.fw.compose_bar = bar;
    if let Some(first) = tabs.first() {
        let _ = show_tab(vm, first);
    }
}

pub(crate) fn show_tab(vm: &mut Vm, class: &str) -> VmResult<()> {
    vm.steps = 0;
    let pane = vm.fw.compose_pane;
    if pane == 0 {
        return Ok(());
    }
    if let Some(n) = vm.heap.view_mut(pane) {
        n.children.clear();
    }
    let obj = tab_instance(vm, class);
    vm.fw.compose_tab = obj;
    vm.fw.compose_parent = pane;
    super::catalog::reset_home_draw(vm);
    vm.fw.compose_nodes = 0;
    vm.fw.compose_depth = 0;
    let composer = composer(vm);
    if let Err(err) = vm.call_virtual(obj, TAB_CONTENT, &[composer, 0]) {
        note(vm, err);
    }
    if vm.heap.view(pane).map(|n| n.children.is_empty()).unwrap_or(true) {
        let label = pretty_tab(class, &tab_label(vm, obj));
        if !label.is_empty() {
            add_text(vm, &label);
        }
    }
    mark_selected(vm, class);
    super::series::profile_row(vm);
    vm.fw.ui_dirty = true;
    Ok(())
}

fn tab_instance(vm: &mut Vm, class: &str) -> u32 {
    let _ = vm.ensure_init(class);
    let key = Rc::from(format!("{class}->INSTANCE"));
    if let Some(&v) = vm.statics.get(&key) {
        if v != 0 {
            return v as u32;
        }
    }
    vm.heap.new_obj(class)
}

fn pretty_tab(class: &str, raw: &str) -> String {
    let simple = class.rsplit(['/', '$']).next().unwrap_or(class).trim_end_matches(';');
    let raw = raw.trim();
    if raw.is_empty() || raw == simple || raw.contains('@') {
        return simple.trim_end_matches("Tab").to_string();
    }
    if let Some(stem) = raw.strip_suffix("Tab") {
        if !stem.is_empty() && stem.chars().all(|c| c.is_ascii_alphanumeric()) {
            return stem.to_string();
        }
    }
    raw.to_string()
}

fn tab_label(vm: &mut Vm, obj: u32) -> String {
    if obj == 0 {
        return String::new();
    }
    match vm.call_virtual(obj, "toString()Ljava/lang/String;", &[]) {
        Ok(r) => vm.str_of(r as u32).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

fn mark_selected(vm: &mut Vm, class: &str) {
    let bar = vm.fw.compose_bar;
    let Some(children) = vm.heap.view(bar).map(|n| n.children.clone()) else {
        return;
    };
    let marker = format!("compose-tab:{class}");
    for id in children {
        let Some(n) = vm.heap.view_mut(id) else { continue };
        let on = n.xml_onclick.as_deref() == Some(marker.as_str());
        n.text_style = if on { 1 } else { 0 };
        n.text_color = Some(if on { 0xff_67_50_a4 } else { 0xff_49_45_4f });
    }
}

fn is_container(name: &str) -> bool {
    const BASES: &[&str] = &[
        "Column",
        "Row",
        "Box",
        "BoxWithConstraints",
        "Scaffold",
        "Surface",
        "Card",
        "Button",
        "TextButton",
        "OutlinedButton",
        "FilledTonalButton",
        "ElevatedButton",
        "IconButton",
        "FloatingActionButton",
        "ExtendedFloatingActionButton",
        "NavigationBar",
        "NavigationBarItem",
        "NavigationRail",
        "NavigationRailItem",
        "TabRow",
        "ScrollableTabRow",
        "Tab",
        "LazyColumn",
        "LazyRow",
        "LazyVerticalGrid",
        "AlertDialog",
        "Dialog",
        "ModalBottomSheet",
        "ListItem",
        "DropdownMenu",
        "AnimatedVisibility",
        "Crossfade",
        "CompositionLocalProvider",
        "ProvideTextStyle",
        "MaterialTheme",
        "BadgedBox",
        "FlowRow",
        "FlowColumn",
        "BottomAppBar",
        "TopAppBar",
        "CenterAlignedTopAppBar",
        "SmallTopAppBar",
        "MediumTopAppBar",
        "LargeTopAppBar",
        "PullToRefreshBox",
        "HorizontalPager",
    ];
    BASES.iter().any(|base| stem(name, base))
}

fn stem(name: &str, base: &str) -> bool {
    let Some(rest) = name.strip_prefix(base) else { return false };
    rest.is_empty() || rest.starts_with('-') || rest.starts_with('$')
}

fn state_of(vm: &mut Vm, value: u32) -> u32 {
    let o = vm.heap.new_obj("Landroidx/compose/runtime/ParcelableSnapshotMutableState;");
    vm.heap.set_field(o, Rc::from("$v"), value as u64);
    o
}

fn first_string(vm: &Vm, c: &NativeCall) -> Option<String> {
    for i in 0..c.param_count() {
        if c.param_char(i) != b'L' {
            continue;
        }
        let obj = c.obj(i);
        if let Some(text) = vm.heap.str(obj) {
            return Some(text.to_string());
        }
        let inner = vm.heap.field(obj, "text");
        if let Some(text) = vm.heap.str(inner as u32) {
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
    }
    None
}

fn paper(vm: &Vm) -> u32 {
    if vm.fw.package == "moe.atsu" { 0xff_14_12_18 } else { 0xff_ff_fb_fe }
}

fn ink(vm: &Vm) -> u32 {
    if vm.fw.package == "moe.atsu" { 0xff_ec_e6_f0 } else { 0xff00_0000 }
}

fn text_field(vm: &mut Vm, c: &NativeCall) {
    let parent = vm.fw.compose_parent;
    if parent == 0 {
        return;
    }
    let index = vm.fw.atsu_inputs;
    vm.fw.atsu_inputs = index.saturating_add(1);
    let color = ink(vm);
    let value = first_string(vm, c).unwrap_or_default();
    let view = views::new_view(vm, "Landroid/widget/EditText;");
    if let Some(n) = vm.heap.view_mut(view) {
        n.text = value;
        n.width = MATCH;
        n.password = index == 1;
        n.hint = match index {
            0 => "Username".to_string(),
            1 => "Password".to_string(),
            _ => String::new(),
        };
        n.text_color = Some(color);
        n.margin = [0.0, 8.0, 0.0, 0.0];
    }
    views::add_child(vm, parent, view);
}

fn add_text(vm: &mut Vm, text: &str) {
    let parent = vm.fw.compose_parent;
    if parent == 0 {
        return;
    }
    let color = ink(vm);
    let view = views::new_view(vm, "Landroid/widget/TextView;");
    if let Some(n) = vm.heap.view_mut(view) {
        n.text = text.to_string();
        n.text_size = 16.0;
        n.text_color = Some(color);
        n.width = MATCH;
        n.padding = [0.0, 4.0, 0.0, 4.0];
    }
    views::add_child(vm, parent, view);
}

fn open_slots(vm: &mut Vm, c: &NativeCall) -> VmResult<()> {
    let mut slots = Vec::new();
    for i in 0..c.param_count() {
        if c.param_char(i) != b'L' {
            continue;
        }
        let obj = c.obj(i);
        if slot_block(vm, obj) != 0 {
            slots.push(obj);
        }
    }
    if slots.is_empty() {
        return Ok(());
    }
    let horizontal = stem(c.name.as_ref(), "Row") || stem(c.name.as_ref(), "LazyRow") || stem(c.name.as_ref(), "FlowRow") || c.name.contains("NavigationBar") || c.name.contains("TabRow");
    let click = if is_button(c.name.as_ref()) { find_click(vm, c) } else { 0 };
    for obj in slots {
        let parent = vm.fw.compose_parent;
        let group = views::new_view(vm, "Landroid/widget/LinearLayout;");
        if let Some(n) = vm.heap.view_mut(group) {
            n.vertical = !horizontal;
            n.width = MATCH;
            n.padding = [0.0, 4.0, 0.0, 4.0];
            if click != 0 {
                n.clickable = true;
                n.on_click = click;
            }
        }
        if parent != 0 {
            views::add_child(vm, parent, group);
        }
        vm.fw.compose_nodes += 1;
        if vm.fw.compose_nodes > 2000 {
            vm.fw.compose_parent = parent;
            continue;
        }
        vm.fw.compose_parent = group;
        vm.fw.compose_depth += 1;
        if vm.fw.compose_depth <= 80 {
            if let Err(err) = run_content(vm, obj) {
                note(vm, err);
            }
        }
        vm.fw.compose_depth = vm.fw.compose_depth.saturating_sub(1);
        vm.fw.compose_parent = parent;
    }
    Ok(())
}

fn slot_block(vm: &mut Vm, obj: u32) -> u32 {
    let block = unwrap_block(vm, obj);
    if block == 0 {
        return 0;
    }
    if vm.has_app_method(block, "invoke(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;")
        || vm.has_app_method(block, "invoke(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;")
        || vm.has_app_method(block, "invoke(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;")
        || vm.has_app_method(block, "invoke(Ljava/lang/Object;)Ljava/lang/Object;")
    {
        block
    } else {
        0
    }
}

fn unwrap_block(vm: &Vm, obj: u32) -> u32 {
    if obj == 0 {
        return 0;
    }
    let class = vm.heap.class_of(obj).map(|c| c.to_string()).unwrap_or_default();
    if class.contains("ComposableLambdaImpl") {
        let inner = vm.heap.field(obj, "$block") as u32;
        if inner != 0 {
            return inner;
        }
    }
    obj
}

fn run_content(vm: &mut Vm, obj: u32) -> VmResult<u64> {
    let block = unwrap_block(vm, obj);
    if block == 0 {
        return Ok(0);
    }
    let composer = composer(vm);
    let packed = new_box(vm, BoxKind::Int, 0);
    if vm.has_app_method(block, "invoke(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;") {
        return vm.call_virtual(block, "invoke(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", &[composer, packed]);
    }
    if vm.has_app_method(block, "invoke(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;") {
        let pad = vm.heap.new_obj("Landroidx/compose/foundation/layout/PaddingValues;");
        return vm.call_virtual(
            block,
            "invoke(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            &[pad, composer, packed],
        );
    }
    if vm.has_app_method(block, "invoke(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;") {
        let scope = vm.heap.new_obj("Landroidx/compose/animation/AnimatedContentScope;");
        let screen = screen_instance(vm);
        return vm.call_virtual(
            block,
            "invoke(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            &[scope, screen, composer, packed],
        );
    }
    if vm.has_app_method(block, "invoke(Ljava/lang/Object;)Ljava/lang/Object;") {
        let scope = vm.heap.new_obj("Landroidx/compose/foundation/lazy/LazyListScope;");
        return vm.call_virtual(block, "invoke(Ljava/lang/Object;)Ljava/lang/Object;", &[scope]);
    }
    Ok(0)
}

fn forward_lambda(vm: &mut Vm, c: &NativeCall) -> VmResult<u64> {
    let block = unwrap_block(vm, c.this());
    if block == 0 {
        return Ok(0);
    }
    let mut args = Vec::new();
    for i in 0..c.param_count() {
        match c.param_char(i) {
            b'L' | b'[' => args.push(c.obj(i)),
            b'I' | b'Z' | b'B' | b'S' | b'C' => args.push(new_box(vm, BoxKind::Int, c.int(i) as u64)),
            _ => {}
        }
    }
    let key = match args.len() {
        4 => "invoke(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
        3 => "invoke(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
        _ => "invoke(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
    };
    if vm.has_app_method(block, key) {
        let take = key.matches("Ljava/lang/Object;").count() - 1;
        return vm.call_virtual(block, key, &args[..take.min(args.len())]);
    }
    Ok(0)
}

fn is_screen_query(name: &str) -> bool {
    name == "getLastItem" || name == "lastItem" || name == "getCurrentScreen" || name == "currentScreen"
}

fn screen_instance(vm: &mut Vm) -> u32 {
    if vm.fw.compose_screen != 0 {
        return vm.fw.compose_screen;
    }
    const CONTENT: &str = "Content(Landroidx/compose/runtime/Composer;I)V";
    let mut fallback: Option<Rc<str>> = None;
    let mut home: Option<Rc<str>> = None;
    for (name, cls) in &vm.classes {
        if name.contains('$') {
            continue;
        }
        let has = cls.methods.iter().any(|m| m.key.as_ref() == CONTENT && m.code.is_some());
        if !has {
            continue;
        }
        if name.ends_with("HomeScreen;") {
            home = Some(name.clone());
            break;
        }
        if fallback.is_none() && name.contains("Screen;") {
            fallback = Some(name.clone());
        }
    }
    let Some(class) = home.or(fallback) else {
        return 0;
    };
    let o = vm.heap.new_obj(&class);
    vm.fw.compose_screen = o;
    o
}

fn note(vm: &mut Vm, err: super::vm::Flow) {
    if vm.fw.compose_errors >= 6 {
        vm.fw.compose_errors += 1;
        return;
    }
    vm.fw.compose_errors += 1;
    let msg = fatal_from(vm, err);
    vm.fw.log('W', "nekodroid", &msg);
}
