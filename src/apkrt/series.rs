//! Series page, chapter reader, and sign-in for Atsumaru, drawn in the app's own phone.

use std::rc::Rc;

use super::catalog;
use super::compose;
use super::hosthttp;
use super::views::{self, ViewKind, MATCH, WRAP};
use super::vm::{Flow, Vm};

const CONTENT: &str = "Content(Landroidx/compose/runtime/Composer;I)V";

pub fn open_series(vm: &mut Vm, id: &str) {
    if id.is_empty() {
        return;
    }
    vm.fw.atsu_stack.push(Rc::from(format!("series:{id}")));
    show_current(vm);
}

pub fn open_sign_in(vm: &mut Vm) {
    vm.fw.atsu_stack.push(Rc::from("signin"));
    show_current(vm);
}

pub fn pop(vm: &mut Vm) -> bool {
    if vm.fw.atsu_stack.pop().is_none() {
        return false;
    }
    show_current(vm);
    true
}

pub fn handle(vm: &mut Vm, action: &str) {
    if let Some(id) = action.strip_prefix("atsu-series:") {
        open_series(vm, id);
        return;
    }
    if action == "atsu-signin" {
        open_sign_in(vm);
        return;
    }
    if action == "atsu-login" {
        submit_sign_in(vm);
        return;
    }
    if let Some(rest) = action.strip_prefix("atsu-read:") {
        let mut parts = rest.split('|');
        let manga = parts.next().unwrap_or("");
        let chapter = parts.next().unwrap_or("");
        let kind = parts.next().unwrap_or("c");
        if !manga.is_empty() && !chapter.is_empty() {
            vm.fw.atsu_stack.push(Rc::from(format!("read:{manga}|{chapter}|{kind}")));
            show_current(vm);
        }
    }
}

pub fn submit_sign_in(vm: &mut Vm) {
    let pane = vm.fw.compose_pane;
    let fields = edits(vm, pane);
    let outcome = if vm.fw.atsu_ticket.is_empty() {
        let username = fields.first().map(|h| view_text(vm, *h)).unwrap_or_default();
        let password = fields.get(1).map(|h| view_text(vm, *h)).unwrap_or_default();
        if username.is_empty() || password.is_empty() {
            Auth::Msg("Enter a username and a password.".to_string())
        } else {
            login(vm, &username, &password)
        }
    } else {
        let code = fields
            .iter()
            .rev()
            .find(|h| vm.heap.view(**h).is_some_and(|n| n.hint == "Code"))
            .map(|h| view_text(vm, *h))
            .unwrap_or_default();
        if code.is_empty() {
            Auth::Msg("Enter the code from your authenticator.".to_string())
        } else {
            login_code(vm, &code)
        }
    };
    match outcome {
        Auth::In { name } => {
            vm.fw.atsu_user = name;
            vm.fw.atsu_ticket.clear();
            vm.fw.atsu_note = 0;
            pop(vm);
        }
        Auth::Code => {
            vm.fw.compose_parent = pane;
            if !edits(vm, pane).iter().any(|h| vm.heap.view(*h).is_some_and(|n| n.hint == "Code")) {
                add_field(vm, "Code", false);
            }
            show_note(vm, "Enter the code from your authenticator.");
        }
        Auth::Msg(text) => show_note(vm, &text),
    }
    vm.fw.ui_dirty = true;
}

pub fn profile_row(vm: &mut Vm) {
    let class = vm.heap.class_of(vm.fw.compose_tab).map(|c| c.to_string()).unwrap_or_default();
    if vm.fw.package != "moe.atsu" || !vm.fw.atsu_stack.is_empty() || !class.ends_with("ProfileTab;") {
        return;
    }
    if !vm.fw.atsu_user.is_empty() {
        vm.fw.compose_parent = vm.fw.compose_pane;
        add_text(vm, &vm.fw.atsu_user.clone(), 18.0);
        return;
    }
    let view = views::new_view(vm, "Landroid/widget/Button;");
    if let Some(n) = vm.heap.view_mut(view) {
        n.text = "Sign in".to_string();
        n.text_size = 15.0;
        n.width = MATCH;
        n.clickable = true;
        n.xml_onclick = Some("atsu-signin".to_string());
        n.margin = [0.0, 16.0, 0.0, 0.0];
    }
    views::add_child(vm, vm.fw.compose_pane, view);
}

fn show_current(vm: &mut Vm) {
    vm.steps = 0;
    let top = vm.fw.atsu_stack.last().map(|s| s.to_string());
    match top.as_deref() {
        None => {
            if let Some(class) = vm.heap.class_of(vm.fw.compose_tab) {
                let class = class.to_string();
                let _ = compose::show_tab(vm, &class);
            }
        }
        Some(screen) if screen.starts_with("series:") => draw_series(vm, &screen["series:".len()..]),
        Some(screen) if screen.starts_with("read:") => draw_read(vm, &screen["read:".len()..]),
        Some("signin") => draw_sign_in(vm),
        Some(_) => {}
    }
    vm.fw.ui_dirty = true;
}

fn draw_series(vm: &mut Vm, id: &str) {
    clear_pane(vm);
    let url = format!("https://atsu.moe/api/manga/page?id={}", form_escape(id));
    let Some(body) = hosthttp::get(&url) else {
        add_text(vm, "Couldn't open this series.", 16.0);
        return;
    };
    let Some(page) = object_after(&body, "mangaPage") else {
        add_text(vm, "Couldn't open this series.", 16.0);
        return;
    };
    let title = depth_string(&page, "title");
    let synopsis = depth_string(&page, "synopsis");
    let medium = depth_string(&page, "medium");
    let poster = json_string(&page, "smallImage");
    if !title.is_empty() {
        add_text(vm, &title, 22.0);
    }
    if !medium.is_empty() {
        add_text(vm, &medium, 13.0);
    }
    if !poster.is_empty() {
        add_image(vm, &catalog::cdn(&poster), 140.0, 200.0);
    }
    if !synopsis.is_empty() {
        let shown: String = synopsis.chars().take(700).collect();
        add_text(vm, &shown, 14.0);
    }
    add_text(vm, "Chapters", 18.0);
    let novel = medium == "Novel";
    let mut count = 0usize;
    for chapter in objects_after(&page, "chapters") {
        if count == 40 {
            add_text(vm, "More chapters are on the site.", 13.0);
            break;
        }
        let cid = json_string(&chapter, "id");
        let label = json_string(&chapter, "title");
        if cid.is_empty() || label.is_empty() {
            continue;
        }
        let pages = json_number(&chapter, "pageCount");
        let kind = if novel || pages == 0 { "n" } else { "c" };
        let view = views::new_view(vm, "Landroid/widget/Button;");
        if let Some(n) = vm.heap.view_mut(view) {
            n.text = label;
            n.text_size = 14.0;
            n.width = MATCH;
            n.clickable = true;
            n.xml_onclick = Some(format!("atsu-read:{id}|{cid}|{kind}"));
            n.margin = [0.0, 4.0, 0.0, 0.0];
        }
        views::add_child(vm, vm.fw.compose_parent, view);
        count += 1;
    }
    if count == 0 {
        add_text(vm, "No chapters.", 14.0);
    }
}

fn draw_read(vm: &mut Vm, spec: &str) {
    clear_pane(vm);
    let mut parts = spec.split('|');
    let manga = parts.next().unwrap_or("");
    let chapter = parts.next().unwrap_or("");
    let kind = parts.next().unwrap_or("c");
    if kind == "n" {
        draw_novel(vm, manga, chapter);
    } else {
        draw_comic(vm, manga, chapter);
    }
}

fn draw_comic(vm: &mut Vm, manga: &str, chapter: &str) {
    let url = format!(
        "https://atsu.moe/api/read/chapter?mangaId={}&chapterId={}",
        form_escape(manga),
        form_escape(chapter)
    );
    let Some(body) = hosthttp::get(&url) else {
        add_text(vm, "Couldn't open this chapter.", 16.0);
        return;
    };
    let Some(node) = object_after(&body, "readChapter") else {
        add_text(vm, "Couldn't open this chapter.", 16.0);
        return;
    };
    let title = json_string(&node, "title");
    if !title.is_empty() {
        add_text(vm, &title, 18.0);
    }
    let mut pages = 0usize;
    for page in objects_after(&node, "pages") {
        let image = json_string(&page, "image");
        if image.is_empty() {
            continue;
        }
        add_image(vm, &catalog::cdn(&image), MATCH, WRAP);
        pages += 1;
    }
    if pages == 0 {
        add_text(vm, "This chapter has no pages.", 14.0);
    }
}

fn draw_novel(vm: &mut Vm, manga: &str, chapter: &str) {
    let url = format!(
        "https://atsu.moe/api/read/novelChapter?mangaId={}&chapterId={}",
        form_escape(manga),
        form_escape(chapter)
    );
    let Some(body) = hosthttp::get(&url) else {
        add_text(vm, "Couldn't open this chapter.", 16.0);
        return;
    };
    let Some(node) = object_after(&body, "readNovelChapter") else {
        add_text(vm, "Couldn't open this chapter.", 16.0);
        return;
    };
    let title = json_string(&node, "title");
    if !title.is_empty() {
        add_text(vm, &title, 18.0);
    }
    let mut shown = 0usize;
    for paragraph in strings_after(&node, "paragraphs") {
        let line = paragraph.trim();
        if line.is_empty() {
            continue;
        }
        if shown == 240 {
            add_text(vm, "The rest of the chapter is on the site.", 13.0);
            break;
        }
        add_text(vm, line, 15.0);
        shown += 1;
    }
    if shown == 0 {
        add_text(vm, "This chapter has no text.", 14.0);
    }
}

fn draw_sign_in(vm: &mut Vm) {
    clear_pane(vm);
    add_text(vm, "Sign in", 22.0);
    vm.fw.atsu_inputs = 0;
    let screen = vm.heap.new_obj("Lmoe/atsu/auth/SignInScreen;");
    let composer = vm.fw.compose_composer;
    let before = vm.steps;
    vm.fw.compose_parent = vm.fw.compose_pane;
    match vm.call_virtual(screen, CONTENT, &[composer, 0]) {
        Err(Flow::Fatal(_)) => vm.steps = before,
        _ => {}
    }
    vm.fw.compose_parent = vm.fw.compose_pane;
    if edits(vm, vm.fw.compose_pane).is_empty() {
        add_field(vm, "Username", false);
        add_field(vm, "Password", true);
        let button = views::new_view(vm, "Landroid/widget/Button;");
        if let Some(n) = vm.heap.view_mut(button) {
            n.text = "Sign in".to_string();
            n.text_size = 15.0;
            n.width = MATCH;
            n.clickable = true;
            n.xml_onclick = Some("atsu-login".to_string());
            n.margin = [0.0, 12.0, 0.0, 0.0];
        }
        views::add_child(vm, vm.fw.compose_pane, button);
    }
}

enum Auth {
    In { name: String },
    Code,
    Msg(String),
}

fn login(vm: &mut Vm, username: &str, password: &str) -> Auth {
    let body = format!("username={}&password={}", form_escape(username), form_escape(password));
    let Some(raw) = hosthttp::post("https://atsu.moe/api/auth/login", &body, "application/x-www-form-urlencoded") else {
        return Auth::Msg("Couldn't reach Atsumaru.".to_string());
    };
    read_login(vm, &raw)
}

fn login_code(vm: &mut Vm, code: &str) -> Auth {
    let ticket = vm.fw.atsu_ticket.clone();
    let body = format!("{{\"ticket\":\"{}\",\"code\":\"{}\"}}", json_escape(&ticket), json_escape(code));
    let Some(raw) = hosthttp::post("https://atsu.moe/api/auth/login/totp", &body, "application/json") else {
        return Auth::Msg("Couldn't reach Atsumaru.".to_string());
    };
    read_login(vm, &raw)
}

fn read_login(vm: &mut Vm, raw: &str) -> Auth {
    if let Some(me) = object_after(raw, "me") {
        if me.starts_with('{') {
            vm.fw.atsu_ticket.clear();
            return Auth::In { name: display_name(&me) };
        }
    }
    let err = json_string(raw, "error");
    if !err.is_empty() {
        return Auth::Msg(err);
    }
    let ticket = json_string(raw, "ticket");
    if !ticket.is_empty() {
        vm.fw.atsu_ticket = ticket;
        return Auth::Code;
    }
    if json_string(raw, "status") == "totp" {
        return Auth::Code;
    }
    if raw.is_empty() {
        return Auth::Msg("Couldn't reach Atsumaru.".to_string());
    }
    Auth::Msg("Sign in failed.".to_string())
}

fn display_name(me: &str) -> String {
    for key in ["username", "name", "displayName"] {
        let value = json_string(me, key);
        if !value.is_empty() {
            return value;
        }
    }
    "Signed in".to_string()
}

fn show_note(vm: &mut Vm, text: &str) {
    let pane = vm.fw.compose_pane;
    let note = vm.fw.atsu_note;
    if note != 0 && vm.heap.view(note).is_some() {
        if let Some(n) = vm.heap.view_mut(note) {
            n.text = text.to_string();
        }
        return;
    }
    vm.fw.compose_parent = pane;
    let view = views::new_view(vm, "Landroid/widget/TextView;");
    if let Some(n) = vm.heap.view_mut(view) {
        n.text = text.to_string();
        n.text_size = 15.0;
        n.text_color = Some(0xff_ec_e6_f0);
        n.width = MATCH;
        n.padding = [0.0, 6.0, 0.0, 3.0];
        n.title = "atsu-note".to_string();
    }
    views::add_child(vm, pane, view);
    vm.fw.atsu_note = view;
}

fn json_escape(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn clear_pane(vm: &mut Vm) {
    let pane = vm.fw.compose_pane;
    if let Some(n) = vm.heap.view_mut(pane) {
        n.children.clear();
    }
    vm.fw.compose_parent = pane;
    vm.fw.compose_nodes = 0;
    vm.fw.compose_depth = 0;
}

fn add_text(vm: &mut Vm, text: &str, size: f32) {
    let parent = vm.fw.compose_parent;
    if parent == 0 || text.is_empty() {
        return;
    }
    let color = if vm.fw.package == "moe.atsu" { 0xff_ec_e6_f0 } else { 0xff00_0000 };
    let view = views::new_view(vm, "Landroid/widget/TextView;");
    if let Some(n) = vm.heap.view_mut(view) {
        n.text = text.to_string();
        n.text_size = size;
        n.text_color = Some(color);
        n.width = MATCH;
        n.padding = [0.0, 3.0, 0.0, 3.0];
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
    }
    views::add_child(vm, parent, view);
}

fn add_field(vm: &mut Vm, hint: &str, password: bool) {
    let parent = vm.fw.compose_parent;
    if parent == 0 {
        return;
    }
    let view = views::new_view(vm, "Landroid/widget/EditText;");
    if let Some(n) = vm.heap.view_mut(view) {
        n.hint = hint.to_string();
        n.width = MATCH;
        n.password = password;
        n.text_color = Some(0xff_ec_e6_f0);
        n.margin = [0.0, 8.0, 0.0, 0.0];
    }
    views::add_child(vm, parent, view);
}

fn edits(vm: &Vm, node: u32) -> Vec<u32> {
    let mut out = Vec::new();
    fn walk(vm: &Vm, node: u32, out: &mut Vec<u32>) {
        let Some(view) = vm.heap.view(node) else { return };
        if view.kind == ViewKind::Edit {
            out.push(node);
        }
        let kids = view.children.clone();
        for child in kids {
            walk(vm, child, out);
        }
    }
    walk(vm, node, &mut out);
    out
}

fn view_text(vm: &Vm, handle: u32) -> String {
    vm.heap.view(handle).map(|n| n.text.clone()).unwrap_or_default()
}

fn form_escape(text: &str) -> String {
    let mut out = String::new();
    for b in text.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn object_after(body: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let at = body.find(&pat)?;
    let rest = &body[at + pat.len()..];
    let brace = rest.find('{')?;
    balanced(&rest[brace..], '{', '}')
}

fn objects_after(body: &str, key: &str) -> Vec<String> {
    let Some(array) = array_after(body, key) else { return Vec::new() };
    let mut out = Vec::new();
    let mut rest = array.as_str();
    while let Some(start) = rest.find('{') {
        let Some(obj) = balanced(&rest[start..], '{', '}') else { break };
        let next = start + obj.len();
        out.push(obj);
        rest = &rest[next..];
    }
    out
}

fn strings_after(body: &str, key: &str) -> Vec<String> {
    let Some(array) = array_after(body, key) else { return Vec::new() };
    let mut out = Vec::new();
    let mut chars = array.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '"' {
            continue;
        }
        let mut s = String::new();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('u') => {
                        let hex: String = chars.by_ref().take(4).collect();
                        if let Ok(code) = u32::from_str_radix(&hex, 16) {
                            if let Some(decoded) = char::from_u32(code) {
                                s.push(decoded);
                            }
                        }
                    }
                    Some(next) => s.push(next),
                    None => {}
                }
                continue;
            }
            if c == '"' {
                break;
            }
            s.push(c);
        }
        out.push(s);
    }
    out
}

fn array_after(body: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let at = body.find(&pat)?;
    let rest = &body[at + pat.len()..];
    let bracket = rest.find('[')?;
    balanced(&rest[bracket..], '[', ']')
}

fn balanced(text: &str, open: char, close: char) -> Option<String> {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    let mut end = None;
    for (idx, ch) in text.char_indices() {
        if in_str {
            if esc {
                esc = false;
                continue;
            }
            if ch == '\\' {
                esc = true;
                continue;
            }
            if ch == '"' {
                in_str = false;
            }
            continue;
        }
        if ch == '"' {
            in_str = true;
        } else if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                end = Some(idx);
                break;
            }
        }
    }
    end.map(|idx| text[..=idx].to_string())
}

fn depth_string(obj: &str, key: &str) -> String {
    let pat = format!("\"{key}\"");
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for (idx, ch) in obj.char_indices() {
        if in_str {
            if esc {
                esc = false;
                continue;
            }
            if ch == '\\' {
                esc = true;
                continue;
            }
            if ch == '"' {
                in_str = false;
            }
            continue;
        }
        if ch == '"' {
            if depth == 1 && obj[idx..].starts_with(&pat) {
                let rest = obj[idx + pat.len()..].trim_start_matches([' ', '\t', '\n', '\r']);
                if let Some(rest) = rest.strip_prefix(':') {
                    return decode_string(rest.trim_start_matches([' ', '\t', '\n', '\r']));
                }
            }
            in_str = true;
            continue;
        }
        if ch == '{' || ch == '[' {
            depth += 1;
        } else if ch == '}' || ch == ']' {
            depth -= 1;
        }
    }
    String::new()
}

fn decode_string(rest: &str) -> String {
    let Some(stripped) = rest.strip_prefix('"') else { return String::new() };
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
    out
}

fn json_string(obj: &str, key: &str) -> String {
    let pat = format!("\"{key}\"");
    let mut from = 0usize;
    let rest_of = loop {
        let Some(rel) = obj[from..].find(&pat) else { return String::new() };
        let at = from + rel;
        let rest = obj[at + pat.len()..].trim_start_matches([' ', '\t', '\n', '\r']);
        if let Some(rest) = rest.strip_prefix(':') {
            break rest.trim_start_matches([' ', '\t', '\n', '\r']);
        }
        from = at + pat.len();
    };
    let Some(stripped) = rest_of.strip_prefix('"') else { return String::new() };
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
    out
}

fn json_number(obj: &str, key: &str) -> i64 {
    let pat = format!("\"{key}\"");
    let Some(at) = obj.find(&pat) else { return 0 };
    let rest = obj[at + pat.len()..].trim_start_matches([' ', '\t', '\n', '\r', ':']);
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
    digits.parse().unwrap_or(0)
}
