//! Object heap. References are 32-bit handles; 0 is null. No GC: small apps only.

use std::collections::HashMap;
use std::rc::Rc;

use super::views::ViewNode;

#[derive(Debug, Default)]
pub struct IntentData {
    pub target: Option<Rc<str>>,
    pub action: Option<String>,
    pub data: Option<String>,
    /// (key, shorty type tag, raw value)
    pub extras: Vec<(String, u8, u64)>,
}

#[derive(Debug, Default)]
pub enum Native {
    #[default]
    None,
    Str(Rc<str>),
    Array(Vec<u64>),
    Builder(String),
    Boxed(u64),
    List(Vec<u32>),
    Map(Vec<(u32, u32)>),
    Iter { items: Vec<u32>, pos: usize, src: u32 },
    Class(Rc<str>),
    View(Box<ViewNode>),
    Intent(Box<IntentData>),
    Random(u64),
    Prefs(String),
    Rules(Vec<(u8, i32, u8)>),
    Stream { data: Rc<Vec<u8>>, pos: usize },
}

#[derive(Debug)]
pub struct Obj {
    pub class: Rc<str>,
    pub fields: HashMap<Rc<str>, u64>,
    pub native: Native,
}

pub struct Heap {
    objs: Vec<Option<Obj>>,
    class_names: HashMap<String, Rc<str>>,
}

impl Default for Heap {
    fn default() -> Self {
        Heap { objs: vec![None], class_names: HashMap::new() }
    }
}

impl Heap {
    pub fn intern_class(&mut self, name: &str) -> Rc<str> {
        if let Some(c) = self.class_names.get(name) {
            return c.clone();
        }
        let rc: Rc<str> = Rc::from(name);
        self.class_names.insert(name.to_string(), rc.clone());
        rc
    }

    pub fn alloc(&mut self, class: Rc<str>, native: Native) -> u32 {
        self.objs.push(Some(Obj { class, fields: HashMap::new(), native }));
        (self.objs.len() - 1) as u32
    }

    pub fn new_obj(&mut self, class: &str) -> u32 {
        let c = self.intern_class(class);
        self.alloc(c, Native::None)
    }

    pub fn new_str(&mut self, s: &str) -> u32 {
        let c = self.intern_class("Ljava/lang/String;");
        self.alloc(c, Native::Str(Rc::from(s)))
    }

    pub fn new_array(&mut self, class: &str, data: Vec<u64>) -> u32 {
        let c = self.intern_class(class);
        self.alloc(c, Native::Array(data))
    }

    pub fn get(&self, r: u32) -> Option<&Obj> {
        self.objs.get(r as usize).and_then(|o| o.as_ref())
    }

    pub fn get_mut(&mut self, r: u32) -> Option<&mut Obj> {
        self.objs.get_mut(r as usize).and_then(|o| o.as_mut())
    }

    pub fn class_of(&self, r: u32) -> Option<Rc<str>> {
        self.get(r).map(|o| o.class.clone())
    }

    pub fn str(&self, r: u32) -> Option<Rc<str>> {
        match &self.get(r)?.native {
            Native::Str(s) => Some(s.clone()),
            Native::Builder(s) => Some(Rc::from(s.as_str())),
            _ => None,
        }
    }

    pub fn array(&self, r: u32) -> Option<&Vec<u64>> {
        match &self.get(r)?.native {
            Native::Array(v) => Some(v),
            _ => None,
        }
    }

    pub fn array_mut(&mut self, r: u32) -> Option<&mut Vec<u64>> {
        match &mut self.get_mut(r)?.native {
            Native::Array(v) => Some(v),
            _ => None,
        }
    }

    pub fn view(&self, r: u32) -> Option<&ViewNode> {
        match &self.get(r)?.native {
            Native::View(v) => Some(v),
            _ => None,
        }
    }

    pub fn view_mut(&mut self, r: u32) -> Option<&mut ViewNode> {
        match &mut self.get_mut(r)?.native {
            Native::View(v) => Some(v),
            _ => None,
        }
    }

    pub fn field(&self, r: u32, name: &str) -> u64 {
        self.get(r).and_then(|o| o.fields.get(name).copied()).unwrap_or(0)
    }

    pub fn set_field(&mut self, r: u32, name: Rc<str>, v: u64) {
        if let Some(o) = self.get_mut(r) {
            o.fields.insert(name, v);
        }
    }

    pub fn len(&self) -> usize {
        self.objs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objs.len() <= 1
    }
}
