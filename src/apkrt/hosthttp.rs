//! Same-origin GET used by the browser build. Native tests stay offline.

#[cfg(target_arch = "wasm32")]
mod imp {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = globalThis, js_name = __nekoSyncGet, catch)]
        fn neko_sync_get(url: &str) -> Result<String, JsValue>;
        #[wasm_bindgen(js_namespace = globalThis, js_name = __nekoSyncPost, catch)]
        fn neko_sync_post(url: &str, body: &str, content_type: &str) -> Result<String, JsValue>;
    }

    pub fn get(url: &str) -> Option<String> {
        match neko_sync_get(url) {
            Ok(body) if !body.is_empty() => Some(body),
            _ => None,
        }
    }

    pub fn post(url: &str, body: &str, content_type: &str) -> Option<String> {
        match neko_sync_post(url, body, content_type) {
            Ok(body) if !body.is_empty() => Some(body),
            _ => None,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    pub fn get(_url: &str) -> Option<String> {
        None
    }

    pub fn post(_url: &str, _body: &str, _content_type: &str) -> Option<String> {
        None
    }
}

pub fn get(url: &str) -> Option<String> {
    imp::get(url)
}

pub fn post(url: &str, body: &str, content_type: &str) -> Option<String> {
    imp::post(url, body, content_type)
}
