//! Live home rails for Atsumaru, fed into the app's own HomeViewModel and Poster widgets.

use std::rc::Rc;

use super::heap::Native;
use super::hosthttp;
use super::jutil;
use super::native::s;
use super::views::{self, ViewKind, MATCH, WRAP};
use super::vm::{Flow, NativeCall, Vm, VmResult};

const HOME_CLASS: &str = "Lmoe/atsu/home/HomeViewModel;";
const POSTER_KEY: &str = "Poster(Lmoe/atsu/api/PosterItem;Lkotlin/jvm/functions/Function0;Landroidx/compose/ui/Modifier;ZLjava/lang/String;Lkotlin/jvm/functions/Function0;ZLandroidx/compose/runtime/Composer;II)V";

const RAILS: &[(&str, &str, &str)] = &[
    ("hot-arrivals", "Hot Arrivals", "https://atsu.moe/api/home2/hotArrivals"),
    ("popular", "Popular", "https://atsu.moe/api/home2/popular"),
    ("rising", "Rising", "https://atsu.moe/api/home2/rising"),
    ("hidden-gems", "Hidden Gems", "https://atsu.moe/api/home2/hiddenGems"),
    ("most-bookmarked", "Most Bookmarked", "https://atsu.moe/api/home2/mostBookmarked"),
    ("recently-added", "Recently Added", "https://atsu.moe/api/home2/recentlyAdded"),
];

struct Poster {
    id: String,
    title: String,
    image: String,
    small: String,
    medium: String,
    large: String,
    kind: String,
    medium_name: String,
}

pub fn hook(vm: &mut Vm, c: &NativeCall) -> VmResult<Option<u64>> {
    let name = c.name.as_ref();
    if name == "getValue" && c.class.contains("StateFlow") {
        return Ok(Some(vm.heap.field(c.this(), "$v")));
    }
    if name == "posterUrl" || name == "staticImageUrl" {
        return Ok(Some(image_url(vm, c)));
    }
    if name.starts_with("AsyncImage") && vm.fw.compose_parent != 0 {
        if let Some(url) = http_arg(vm, c) {
            add_image(vm, &url, 104.0, 148.0);
        }
        return Ok(Some(0));
    }
    if name == "PosterRail" && vm.fw.compose_parent != 0 {
        let list = c.obj(1);
        if list != 0 && vm.heap.field(list, "$drawn") == 0 {
            let title = vm.heap.str(c.obj(0)).map(|t| t.to_string()).unwrap_or_default();
            let items = jutil::collect_items(vm, list).unwrap_or_default();
            draw_posters(vm, &title, &items)?;
            vm.heap.set_field(list, Rc::from("$drawn"), 1);
        }
        return Ok(Some(0));
    }
    if (name == "viewModel" || name.starts_with("viewModel")) && vm.fw.package == "moe.atsu" && mentions_home(vm, c) {
        return Ok(Some(home_view_model(vm) as u64));
    }
    if name == "push" && c.class.contains("Navigator") && vm.fw.package == "moe.atsu" {
        if series_push(vm, c) {
            return Ok(Some(0));
        }
    }
    Ok(None)
}

fn series_push(vm: &mut Vm, c: &NativeCall) -> bool {
    let screen = c.obj(0);
    let class = vm.heap.class_of(screen).map(|n| n.to_string()).unwrap_or_default();
    if class.contains("SignInScreen") {
        super::series::open_sign_in(vm);
        return true;
    }
    if class.contains("MangaPageScreen") {
        let id = vm.heap.str(vm.heap.field(screen, "mangaId") as u32).map(|t| t.to_string()).unwrap_or_default();
        if !id.is_empty() {
            super::series::open_series(vm, &id);
            return true;
        }
    }
    false
}

fn mark(vm: &mut Vm, node: u32, marker: &str) {
    let kids = vm.heap.view(node).map(|n| n.children.clone()).unwrap_or_default();
    if let Some(n) = vm.heap.view_mut(node) {
        n.clickable = true;
        n.xml_onclick = Some(marker.to_string());
    }
    for child in kids {
        mark(vm, child, marker);
    }
}

/// HomeSectionItem threw after the list was already built. Draw the rail if PosterRail never ran.
pub fn section_fallback(vm: &mut Vm, args: &[u32]) {
    let section = args.first().copied().unwrap_or(0);
    let rail = args.get(1).copied().unwrap_or(0);
    let list = vm.heap.field(rail, "items") as u32;
    if list == 0 || vm.heap.field(list, "$drawn") != 0 {
        return;
    }
    let title = str_field(vm, section, "title");
    let items = jutil::collect_items(vm, list).unwrap_or_default();
    let _ = draw_posters(vm, &title, &items);
    vm.heap.set_field(list, Rc::from("$drawn"), 1);
}

fn mentions_home(vm: &Vm, c: &NativeCall) -> bool {
    for i in 0..c.param_count() {
        if c.param_char(i) != b'L' {
            continue;
        }
        let obj = c.obj(i);
        let qn = vm.heap.field(obj, "$qn") as u32;
        if vm.heap.str(qn).is_some_and(|t| t.contains("HomeViewModel")) {
            return true;
        }
        if vm.heap.class_of(obj).is_some_and(|t| t.contains("HomeViewModel")) {
            return true;
        }
    }
    false
}

fn home_view_model(vm: &mut Vm) -> u32 {
    if let Some((_, _, obj)) = vm.fw.view_models.iter().find(|(_, class, _)| class.as_ref() == HOME_CLASS) {
        return *obj;
    }
    let mut sections = Vec::new();
    let mut pairs = Vec::new();
    for (id, title, url) in RAILS {
        let posters = fetch_posters(url);
        if posters.is_empty() {
            continue;
        }
        let items = posters.iter().map(|p| poster_item(vm, p)).collect();
        let list = jutil::new_list(vm, "Ljava/util/ArrayList;", items);
        let rail = vm.heap.new_obj("Lmoe/atsu/home/Rail$Posters;");
        vm.heap.set_field(rail, Rc::from("items"), list as u64);
        let section = vm.heap.new_obj("Lmoe/atsu/home/HomeSection;");
        set_str(vm, section, "id", id);
        set_str(vm, section, "title", title);
        set_str(vm, section, "path", &url.trim_start_matches("https://atsu.moe/api"));
        sections.push(section);
        pairs.push((section, rail));
        pairs.push((s(vm, id) as u32, rail));
    }
    let section_count = sections.len();
    let list = jutil::new_list(vm, "Ljava/util/ArrayList;", sections);
    let map = jutil::new_map(vm, "Ljava/util/LinkedHashMap;", pairs);
    let owner = vm.heap.new_obj(HOME_CLASS);
    let false_box = super::native::new_box(vm, super::native::BoxKind::Bool, 0);
    let announcement = vm.heap.new_obj("Lmoe/atsu/home/Announcement;");
    let onboarding = vm.heap.new_obj("Lmoe/atsu/home/OnboardingProgress;");
    for (field, value) in [
        ("sections", flow(vm, list)),
        ("_sections", flow(vm, list)),
        ("rails", flow(vm, map)),
        ("_rails", flow(vm, map)),
        ("refreshing", flow(vm, false_box)),
        ("_refreshing", flow(vm, false_box)),
        ("restrictive", flow(vm, false_box)),
        ("_restrictive", flow(vm, false_box)),
        ("announcement", flow(vm, announcement)),
        ("_announcement", flow(vm, announcement)),
        ("onboarding", flow(vm, onboarding)),
        ("_onboarding", flow(vm, onboarding)),
    ] {
        vm.heap.set_field(owner, Rc::from(field), value as u64);
    }
    vm.fw.view_models.push((0, Rc::from(HOME_CLASS), owner));
    vm.fw.log('I', "nekodroid", &format!("atsu home sections {section_count}"));
    owner
}

/// PosterRail skips a list it already drew. A new tab pass has to draw it again.
pub fn reset_home_draw(vm: &mut Vm) {
    let Some(owner) = vm.fw.view_models.iter().find(|(_, class, _)| class.as_ref() == HOME_CLASS).map(|(_, _, obj)| *obj) else {
        return;
    };
    let map = vm.heap.field(vm.heap.field(owner, "rails") as u32, "$v") as u32;
    let Some(Native::Map(pairs)) = vm.heap.get(map).map(|o| &o.native) else {
        return;
    };
    let rails: Vec<u32> = pairs.iter().map(|(_, rail)| *rail).collect();
    for rail in rails {
        let list = vm.heap.field(rail, "items") as u32;
        if list != 0 {
            vm.heap.set_field(list, Rc::from("$drawn"), 0);
        }
    }
}

fn flow(vm: &mut Vm, value: u32) -> u32 {
    let obj = vm.heap.new_obj("Lkotlinx/coroutines/flow/ReadonlyStateFlow;");
    vm.heap.set_field(obj, Rc::from("$v"), value as u64);
    obj
}

fn poster_item(vm: &mut Vm, poster: &Poster) -> u32 {
    let obj = vm.heap.new_obj("Lmoe/atsu/api/PosterItem;");
    set_str(vm, obj, "id", &poster.id);
    set_str(vm, obj, "title", &poster.title);
    set_str(vm, obj, "image", &poster.image);
    set_str(vm, obj, "smallImage", &poster.small);
    set_str(vm, obj, "mediumImage", &poster.medium);
    set_str(vm, obj, "largeImage", &poster.large);
    set_str(vm, obj, "type", &poster.kind);
    set_str(vm, obj, "medium", &poster.medium_name);
    obj
}

fn draw_posters(vm: &mut Vm, title: &str, items: &[u32]) -> VmResult<()> {
    let parent = vm.fw.compose_parent;
    if parent == 0 || items.is_empty() {
        return Ok(());
    }
    if !title.is_empty() {
        add_label(vm, title, 18.0);
    }
    let row = views::new_view(vm, "Landroid/widget/HorizontalScrollView;");
    if let Some(n) = vm.heap.view_mut(row) {
        n.vertical = false;
        n.width = MATCH;
        n.height = WRAP;
        n.padding = [0.0, 4.0, 0.0, 8.0];
    }
    views::add_child(vm, parent, row);
    let saved = vm.fw.compose_parent;
    for item in items.iter().copied().take(6) {
        let card = views::new_view(vm, "Landroid/widget/LinearLayout;");
        if let Some(n) = vm.heap.view_mut(card) {
            n.vertical = true;
            n.width = 112.0;
            n.margin = [0.0, 0.0, 8.0, 0.0];
        }
        views::add_child(vm, row, card);
        vm.fw.compose_parent = card;
        let args = [item, 0, 0, 0, 0, 0, 0, vm.fw.compose_composer, 0, 0];
        if vm.fw.compose_nodes < 1600 {
            match vm.call_static("Lmoe/atsu/ui/PosterKt;", POSTER_KEY, &args) {
                Err(Flow::Fatal(msg)) => return Err(Flow::Fatal(msg)),
                _ => {}
            }
        }
        if !tree_has(vm, card, ViewKind::Image, 0) {
            let path = ["smallImage", "mediumImage", "image", "largeImage"].iter().find_map(|key| {
                let text = str_field(vm, item, key);
                if text.is_empty() { None } else { Some(text) }
            });
            if let Some(path) = path {
                vm.fw.compose_parent = card;
                add_image(vm, &cdn(&path), 104.0, 148.0);
                if let Some(n) = vm.heap.view_mut(card) {
                    if let Some(last) = n.children.pop() {
                        n.children.insert(0, last);
                    }
                }
            }
        }
        if !tree_has(vm, card, ViewKind::Text, 0) {
            let label = str_field(vm, item, "title");
            if !label.is_empty() {
                vm.fw.compose_parent = card;
                add_label(vm, &label, 12.0);
            }
        }
        let id = str_field(vm, item, "id");
        if !id.is_empty() {
            mark(vm, card, &format!("atsu-series:{id}"));
        }
    }
    vm.fw.compose_parent = saved;
    Ok(())
}

fn add_label(vm: &mut Vm, text: &str, size: f32) {
    let parent = vm.fw.compose_parent;
    if parent == 0 {
        return;
    }
    let color = if vm.fw.package == "moe.atsu" { 0xff_ec_e6_f0 } else { 0xff00_0000 };
    let view = views::new_view(vm, "Landroid/widget/TextView;");
    if let Some(n) = vm.heap.view_mut(view) {
        n.text = text.to_string();
        n.text_size = size;
        n.text_color = Some(color);
        n.width = if size < 16.0 { 104.0 } else { MATCH };
        n.padding = [0.0, 2.0, 0.0, 2.0];
    }
    views::add_child(vm, parent, view);
}

fn add_image(vm: &mut Vm, url: &str, w: f32, h: f32) {
    let parent = vm.fw.compose_parent;
    if parent == 0 || url.is_empty() {
        return;
    }
    let view = views::new_view(vm, "Landroid/widget/ImageView;");
    if let Some(n) = vm.heap.view_mut(view) {
        n.image = Some(url.to_string());
        n.width = w;
        n.height = h;
        n.radius = 8.0;
        n.bg = Some(0xff_2a_26_30);
    }
    views::add_child(vm, parent, view);
}

fn tree_has(vm: &Vm, node: u32, kind: ViewKind, depth: u8) -> bool {
    if depth > 6 {
        return false;
    }
    let Some(view) = vm.heap.view(node) else { return false };
    if view.kind == kind && (kind != ViewKind::Image || view.image.is_some()) && (kind != ViewKind::Text || !view.text.is_empty()) {
        return true;
    }
    let kids = view.children.clone();
    kids.iter().any(|child| tree_has(vm, *child, kind, depth + 1))
}

fn image_url(vm: &mut Vm, c: &NativeCall) -> u64 {
    if c.name.as_ref() == "staticImageUrl" {
        let path = vm.heap.str(c.obj(0)).map(|t| t.to_string()).unwrap_or_default();
        return s(vm, &cdn(&path));
    }
    let item = c.obj(0);
    for key in ["smallImage", "mediumImage", "image", "largeImage"] {
        let path = str_field(vm, item, key);
        if !path.is_empty() {
            return s(vm, &cdn(&path));
        }
    }
    s(vm, "")
}

fn http_arg(vm: &Vm, c: &NativeCall) -> Option<String> {
    for i in 0..c.param_count() {
        if c.param_char(i) != b'L' {
            continue;
        }
        let text = vm.heap.str(c.obj(i))?;
        if text.starts_with("http://") || text.starts_with("https://") {
            return Some(text.to_string());
        }
    }
    None
}

pub(crate) fn cdn(path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        return path.to_string();
    }
    if path.starts_with('/') {
        format!("https://cdn.atsu.moe{path}")
    } else if path.is_empty() {
        String::new()
    } else {
        format!("https://cdn.atsu.moe/static/{path}")
    }
}

fn set_str(vm: &mut Vm, obj: u32, field: &str, text: &str) {
    let value = s(vm, text);
    vm.heap.set_field(obj, Rc::from(field), value);
}

fn str_field(vm: &Vm, obj: u32, field: &str) -> String {
    vm.heap.str(vm.heap.field(obj, field) as u32).map(|t| t.to_string()).unwrap_or_default()
}

fn fetch_posters(url: &str) -> Vec<Poster> {
    let Some(body) = hosthttp::get(url) else { return Vec::new() };
    let mut out = Vec::new();
    for obj in json_objects(&body) {
        if json_field(&obj, "isAdult") == "true" {
            continue;
        }
        let title = json_field(&obj, "title");
        let id = json_field(&obj, "id");
        if title.is_empty() || id.is_empty() {
            continue;
        }
        out.push(Poster {
            id,
            title,
            image: json_field(&obj, "image"),
            small: json_field(&obj, "smallImage"),
            medium: json_field(&obj, "mediumImage"),
            large: json_field(&obj, "largeImage"),
            kind: json_field(&obj, "type"),
            medium_name: json_field(&obj, "medium"),
        });
        if out.len() == 6 {
            break;
        }
    }
    out
}

fn json_objects(body: &str) -> Vec<String> {
    let Some(mark) = body.find("\"items\"") else { return Vec::new() };
    let Some(rel) = body[mark..].find('[') else { return Vec::new() };
    let arr = &body[mark + rel..];
    let mut depth = 0i32;
    let mut start = None;
    let mut out = Vec::new();
    for (idx, ch) in arr.char_indices() {
        match ch {
            '[' | '{' => {
                if ch == '{' && depth == 1 {
                    start = Some(idx);
                }
                depth += 1;
            }
            ']' | '}' => {
                depth -= 1;
                if ch == '}' && depth == 1 {
                    if let Some(from) = start.take() {
                        out.push(arr[from..=idx].to_string());
                    }
                }
                if depth <= 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    out
}

fn json_field(obj: &str, key: &str) -> String {
    let pat = format!("\"{key}\"");
    let Some(at) = obj.find(&pat) else { return String::new() };
    let rest = obj[at + pat.len()..].trim_start_matches([' ', '\t', '\n', '\r', ':']);
    if let Some(stripped) = rest.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = stripped.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('u') => {
                        let hex: String = chars.by_ref().take(4).collect();
                        if let Ok(code) = u32::from_str_radix(&hex, 16) {
                            if let Some(decoded) = char::from_u32(code) {
                                out.push(decoded);
                            }
                        }
                    }
                    Some(next) => out.push(next),
                    None => {}
                }
                continue;
            }
            if ch == '"' {
                break;
            }
            out.push(ch);
        }
        return out;
    }
    if rest.starts_with("true") {
        return "true".to_string();
    }
    if rest.starts_with("false") {
        return "false".to_string();
    }
    String::new()
}
