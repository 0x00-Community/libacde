use std::any::Any;
use std::sync::Arc;

use crate::model::{Event, OpenRequest, SaveRequest, Waker};
use crate::render::{ClipboardEntry, DragImage, RenderHandle, SurfaceCommand, WindowFrame};
use crate::runtime::Outgoing;

pub type ClipboardFilesReply = Box<dyn FnOnce(Vec<std::path::PathBuf>) + Send>;

pub trait Window {
    fn window(&self) -> u32;
    fn content_offset(&self) -> (f64, f64);
    fn pump(&self) -> Vec<Event>;
    fn has_events(&self) -> bool;
    fn set_waker(&self, waker: Option<Waker>);
    fn send(&self, command: SurfaceCommand);

    fn open_panel(&self, command: SurfaceCommand) -> bool {
        self.send(command);
        false
    }

    fn minimizable(&self) -> bool {
        true
    }

    fn host_controls(&self) -> bool {
        false
    }

    fn size(&self) -> Option<(u32, u32, f64)> {
        None
    }

    fn hosted(&self) -> bool {
        false
    }

    fn pointer_lock(&self) -> bool {
        false
    }

    fn text_input(&self) -> bool {
        false
    }

    fn start_drag_with_files(&self, data: std::collections::HashMap<String, String>, icon: Option<DragImage>, files: Vec<Outgoing>) {
        drop(files);
        self.send(SurfaceCommand::StartDrag(data, icon));
    }

    fn set_clipboard_with_files(&self, entries: Vec<ClipboardEntry>, files: Vec<Outgoing>) {
        drop(files);
        self.send(SurfaceCommand::SetClipboard(entries));
    }

    fn clipboard_files(&self, reply: ClipboardFilesReply) {
        reply(Vec::new());
    }
}

pub type InputSink = Box<dyn Fn(serde_json::Value) -> bool + Send>;

pub trait Input: Send + Sync {
    fn state(&self) -> Result<serde_json::Value, String>;
    fn set(&self, patch: &serde_json::Value) -> Result<(), String>;
    fn listen(&self, sink: InputSink);
    fn as_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync>;
}

pub trait Display: Send + Sync {
    fn state(&self) -> Result<serde_json::Value, String>;
    fn configure(&self, id: &str, patch: &serde_json::Value) -> Result<(), String>;
    fn listen(&self, sink: InputSink);
    fn as_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync>;
}

pub trait Platform: Send + Sync {
    fn claim(&self, token: u64, render: RenderHandle, frame: WindowFrame, app: Option<String>) -> Result<Box<dyn Window>, String>;

    fn exports(&self) -> crate::host::binding::Values {
        Vec::new()
    }

    fn content_type(&self, extension: &str) -> Option<String> {
        let _ = extension;
        None
    }

    fn choose_folder(&self, title: &str) -> Result<Option<String>, String> {
        Portal.choose_folder(title)
    }

    fn open_files(&self, request: OpenRequest) -> Result<Option<Vec<String>>, String> {
        Portal.open_files(request)
    }

    fn save_file(&self, request: SaveRequest) -> Result<Option<String>, String> {
        Portal.save_file(request)
    }

    fn input(&self) -> Option<Arc<dyn Input>> {
        None
    }

    fn display(&self) -> Option<Arc<dyn Display>> {
        None
    }
}

pub type Shared = Arc<dyn Platform>;

pub struct Portal;

impl Portal {
    #[cfg(target_os = "linux")]
    fn filters(filters: &[crate::model::FileFilter]) -> Vec<crate::runtime::PortalFilter> {
        filters.iter().map(|f| crate::runtime::PortalFilter { name: f.name.clone(), globs: f.globs.clone(), mimes: f.mimes.clone() }).collect()
    }

    pub fn choose_folder(&self, title: &str) -> Result<Option<String>, String> {
        cfg_select! {
            target_os = "linux" => crate::runtime::choose_folder(title),
            _ => Err(format!("choose folder {title:?}: no chooser here")),
        }
    }

    pub fn open_files(&self, request: OpenRequest) -> Result<Option<Vec<String>>, String> {
        cfg_select! {
            target_os = "linux" => crate::runtime::open_files(&request.title, request.multiple, request.directory, &Self::filters(&request.filters)),
            _ => Err(format!("open {:?}: no chooser here", request.title)),
        }
    }

    pub fn save_file(&self, request: SaveRequest) -> Result<Option<String>, String> {
        cfg_select! {
            target_os = "linux" => crate::runtime::save_file(&request.title, &request.name, &Self::filters(&request.filters)),
            _ => Err(format!("save {:?}: no chooser here", request.title)),
        }
    }
}

pub struct Headless;

impl Platform for Headless {
    fn claim(&self, _: u64, _: RenderHandle, _: WindowFrame, _: Option<String>) -> Result<Box<dyn Window>, String> {
        Err("claimSurface: no windows here".into())
    }
}
