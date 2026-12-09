use std::any::Any;
use std::sync::Arc;

use crate::model::{Event, MessageBoxAnswer, MessageBoxRequest, OpenRequest, SaveRequest, Waker};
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

    fn starts_drags(&self) -> bool {
        true
    }

    fn start_drag_with_files(&self, data: std::collections::HashMap<String, String>, icon: Option<DragImage>, files: Vec<Outgoing>) {
        drop(files);
        if !data.is_empty() {
            self.send(SurfaceCommand::StartDrag(data, icon));
        }
    }

    fn set_clipboard_with_files(&self, entries: Vec<ClipboardEntry>, files: Vec<Outgoing>) {
        drop(files);
        if !entries.is_empty() {
            self.send(SurfaceCommand::SetClipboard(entries));
        }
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
    fn started(&self) {}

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

    fn message_box(&self, request: MessageBoxRequest) -> Result<Option<MessageBoxAnswer>, String> {
        let _ = request;
        Ok(None)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Heard(RefCell<Vec<&'static str>>);

    impl Window for Heard {
        fn window(&self) -> u32 {
            1
        }

        fn content_offset(&self) -> (f64, f64) {
            (0.0, 0.0)
        }

        fn pump(&self) -> Vec<Event> {
            Vec::new()
        }

        fn has_events(&self) -> bool {
            false
        }

        fn set_waker(&self, _: Option<Waker>) {}

        fn send(&self, command: SurfaceCommand) {
            self.0.borrow_mut().push(match command {
                SurfaceCommand::StartDrag(..) => "drag",
                SurfaceCommand::SetClipboard(..) => "clipboard",
                _ => "other",
            });
        }
    }

    #[test]
    fn a_frontend_without_files_hears_drags_and_copies_only_when_they_carry_data() {
        let heard = Heard::default();
        let file = || vec![Outgoing::bytes("a.txt", b"a".to_vec())];
        heard.start_drag_with_files(Default::default(), None, file());
        heard.set_clipboard_with_files(Vec::new(), file());
        assert!(heard.0.borrow().is_empty());
        heard.start_drag_with_files([("text/plain".to_owned(), "a".to_owned())].into(), None, file());
        heard.set_clipboard_with_files(vec![ClipboardEntry::text("a")], file());
        let got = std::sync::Arc::new(std::sync::Mutex::new(None));
        let answer = got.clone();
        heard.clipboard_files(Box::new(move |files| *answer.lock().unwrap() = Some(files.len())));
        assert_eq!(*heard.0.borrow(), ["drag", "clipboard"]);
        assert_eq!(*got.lock().unwrap(), Some(0));
    }
}
