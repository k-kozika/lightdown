#![cfg(target_arch = "wasm32")]
mod store;

#[allow(dead_code)]
mod msg {
    include!(concat!(env!("OUT_DIR"), "/messages.rs"));
}

use futures_util::{
    StreamExt,
    future::{AbortHandle, Abortable},
};
use iroh::SecretKey;
use js_sys::{Array, Function, Reflect, Uint8Array};
use lightdown_app::{Row, Selection, Session, validate_name};
use serde::Serialize;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use store::{Source, WebBlobStore};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use wasm_streams::ReadableStream;
use web_sys::File;

fn error(e: impl std::fmt::Display) -> JsValue {
    js_sys::Error::new(&e.to_string()).into()
}

fn identity() -> Result<SecretKey, JsValue> {
    const KEY: &str = "lightdown.identity.v1";
    let storage = web_sys::window()
        .ok_or_else(|| error("Missing window"))?
        .local_storage()?
        .ok_or_else(|| error(msg::ALLOW_STORAGE))?;
    if let Some(value) = storage.get_item(KEY)? {
        let bytes: [u8; 32] = serde_json::from_str(&value).map_err(|_| error(msg::INVALID_KEY))?;
        return Ok(SecretKey::from_bytes(&bytes));
    }
    let key = SecretKey::generate();
    let value = serde_json::to_string(&key.to_bytes()).map_err(error)?;
    storage.set_item(KEY, &value)?;
    if storage.get_item(KEY)?.as_deref() != Some(&value) {
        return Err(error(msg::STORAGE_FAILED));
    }
    Ok(key)
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "SaveTarget")]
    pub type SaveTarget;
    #[wasm_bindgen(method, catch)]
    async fn begin(this: &SaveTarget, kind: &str, name: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(method, catch)]
    async fn add(
        this: &SaveTarget,
        path: &str,
        data: web_sys::ReadableStream,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(method, catch)]
    async fn finish(this: &SaveTarget) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(method, catch)]
    async fn abort(this: &SaveTarget) -> Result<JsValue, JsValue>;
}

#[wasm_bindgen(typescript_custom_section)]
const TARGET: &str = r#"
export interface SaveTarget {
    begin(kind: "file" | "collection", name: string): Promise<void>;
    add(path: string, data: ReadableStream<Uint8Array>): Promise<void>;
    finish(): Promise<void>;
    abort(): Promise<void>;
}
"#;

#[derive(Serialize)]
struct View {
    id: String,
    shared: Vec<String>,
    rows: Vec<Row>,
    selected: usize,
    progress: Option<(usize, usize)>,
    warning: Option<String>,
}

struct State {
    session: Session,
    store: WebBlobStore,
    selection: RefCell<Option<Selection>>,
    on_change: Function,
    progress: Cell<Option<(usize, usize)>>,
    warning: RefCell<Option<String>>,
    query: Cell<u32>,
    publishing: RefCell<Option<AbortHandle>>,
    receiving: RefCell<Option<AbortHandle>>,
}

impl State {
    fn notify(&self) {
        let selection = self.selection.borrow();
        let view = View {
            id: self.session.id().to_string(),
            shared: self
                .session
                .shares
                .entries()
                .into_iter()
                .map(|e| e.name)
                .collect(),
            rows: selection.as_ref().map(Selection::rows).unwrap_or_default(),
            selected: selection.as_ref().map_or(0, Selection::count),
            progress: self.progress.get(),
            warning: self.warning.borrow().clone(),
        };
        drop(selection);
        if let Ok(json) = serde_json::to_string(&view) {
            let _ = self.on_change.call1(&JsValue::NULL, &json.into());
        }
    }

    fn reset(&self) {
        self.session.stop_sharing();
        self.store.clear();
        self.warning.replace(None);
        self.notify();
    }

    async fn publish(&self, files: Array) -> Result<(), JsValue> {
        if files.length() == 0 || files.length() as usize > lightdown::MAX_ENTRIES {
            return Err(error(msg::file_limit(lightdown::MAX_ENTRIES)));
        }
        let mut sources = vec![];
        let mut names = std::collections::HashSet::new();
        for item in files.iter() {
            let name = Reflect::get(&item, &"relativePath".into())?
                .as_string()
                .ok_or_else(|| error("Missing file name"))?;
            validate_name(&name).map_err(error)?;
            if !names.insert(name.clone()) {
                return Err(error(msg::duplicate_file(&name)));
            }
            let file = Reflect::get(&item, &"file".into())?.dyn_into::<File>()?;
            let source = Source::index(name.clone(), file)
                .await
                .map_err(|e| error(format!("{} {e}", msg::reselect(&name))))?;
            sources.push(source);
        }
        Selection::new(
            self.session.id(),
            sources.iter().map(|s| s.entry.clone()).collect(),
        )
        .map_err(error)?;
        for source in sources {
            let entry = source.entry.clone();
            self.store.add(source);
            self.session
                .shares
                .register(entry.name, entry.hash)
                .await
                .map_err(error)?;
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub struct WebSession(Rc<State>);

#[wasm_bindgen]
pub async fn open(on_change: Function) -> Result<WebSession, JsValue> {
    let key = identity()?;
    let (send, mut invalid) = tokio::sync::mpsc::unbounded_channel();
    let store = WebBlobStore::new(move |file| {
        let _ = send.send(file);
    });
    let session = Session::open(key, &store.store).await.map_err(error)?;
    let state = Rc::new(State {
        session,
        store,
        selection: RefCell::default(),
        on_change,
        progress: Cell::default(),
        warning: RefCell::default(),
        query: Cell::default(),
        publishing: RefCell::default(),
        receiving: RefCell::default(),
    });
    let weak = Rc::downgrade(&state);
    spawn_local(async move {
        while let Some(entry) = invalid.recv().await {
            let Some(state) = weak.upgrade() else { break };
            if state.session.shares.unregister(&entry) {
                state
                    .warning
                    .replace(Some(msg::source_changed(&entry.name)));
                state.notify();
            }
        }
    });
    state.notify();
    Ok(WebSession(state))
}

#[wasm_bindgen]
impl WebSession {
    pub async fn share(&self, files: Array) -> Result<(), JsValue> {
        let s = &self.0;
        if s.publishing.borrow().is_some() {
            return Err(error(msg::INDEXING));
        }
        let (handle, registration) = AbortHandle::new_pair();
        s.publishing.replace(Some(handle));
        s.reset();
        let result = Abortable::new(s.publish(files), registration).await;
        s.publishing.take();
        match result {
            Ok(Ok(())) => {
                s.notify();
                Ok(())
            }
            Ok(Err(e)) => {
                s.reset();
                Err(e)
            }
            Err(_) => {
                s.reset();
                Ok(())
            }
        }
    }

    #[wasm_bindgen(js_name = stopSharing)]
    pub fn stop_sharing(&self) {
        if let Some(handle) = self.0.publishing.borrow().as_ref() {
            handle.abort();
        }
        self.0.reset();
    }

    #[wasm_bindgen(js_name = clearPeer)]
    pub fn clear_peer(&self) {
        let s = &self.0;
        s.query.set(s.query.get().wrapping_add(1));
        s.selection.take();
        s.notify();
    }

    pub async fn browse(&self, peer: String) -> Result<(), JsValue> {
        self.clear_peer();
        let s = &self.0;
        let request = s.query.get();
        let result = s.session.browse(&peer).await;
        if request == s.query.get() {
            s.selection.replace(Some(result.map_err(error)?));
            s.notify();
        }
        Ok(())
    }

    pub fn select(&self, id: u32, checked: bool) {
        if let Some(selection) = self.0.selection.borrow_mut().as_mut() {
            selection.select(id, checked);
        }
        self.0.notify();
    }

    pub async fn download(&self, target: SaveTarget) -> Result<(), JsValue> {
        let s = &self.0;
        if s.receiving.borrow().is_some() {
            return Err(error(msg::SAVING));
        }
        let plan = s
            .selection
            .borrow()
            .as_ref()
            .ok_or_else(|| error(msg::MISSING_LISTING))?
            .prepare_download()
            .map_err(error)?;
        let (kind, name) = if plan.collection {
            ("collection", "Lightdown.zip")
        } else {
            ("file", plan.files[0].name.rsplit('/').next().unwrap())
        };
        let (handle, registration) = AbortHandle::new_pair();
        s.receiving.replace(Some(handle));
        let transfer = async {
            target.begin(kind, name).await?;
            for (index, entry) in plan.files.iter().enumerate() {
                s.progress.set(Some((index, plan.files.len())));
                s.notify();
                let path = entry.name.clone();
                let bytes = s
                    .session
                    .client
                    .fetch_stream(plan.peer, entry.hash)
                    .map(move |item| {
                        item.map(|data| JsValue::from(Uint8Array::from(data.as_ref())))
                            .map_err(|e| error(format!("{path}: {e}")))
                    });
                target
                    .add(&entry.name, ReadableStream::from_stream(bytes).into_raw())
                    .await?;
            }
            target.finish().await?;
            Ok(())
        };
        let result = Abortable::new(transfer, registration)
            .await
            .unwrap_or_else(|_| {
                let cancelled = js_sys::Error::new(msg::SAVE_CANCELLED);
                cancelled.set_name("AbortError");
                Err(cancelled.into())
            });
        if result.is_err() {
            let _ = target.abort().await;
        }
        s.receiving.take();
        s.progress.set(None);
        s.notify();
        result
    }

    pub fn cancel(&self) {
        if let Some(handle) = self.0.receiving.borrow().as_ref() {
            handle.abort();
        }
    }

    pub async fn close(&self) -> Result<(), JsValue> {
        self.cancel();
        self.stop_sharing();
        self.clear_peer();
        self.0.session.close().await.map_err(error)?;
        self.0.store.store.shutdown().await.map_err(error)?;
        Ok(())
    }
}
