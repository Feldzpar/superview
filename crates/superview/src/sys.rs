//! What the app needs from the system: files, threads and clocks. In the browser version files
//! live in memory, threads run at once, and the page (web/index.html) opens and saves files.

#[cfg(not(target_arch = "wasm32"))]
pub use std::{fs, thread, time::{Instant, SystemTime}};

#[cfg(target_arch = "wasm32")]
pub use web::{fs, thread};
#[cfg(target_arch = "wasm32")]
pub use web_time::{Instant, SystemTime};

#[cfg(target_arch = "wasm32")]
pub mod web {
    use std::cell::RefCell;
    use std::path::PathBuf;

    use eframe::egui;
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        /// Show the browser's file picker; the file comes back through `sv_open`.
        #[wasm_bindgen(js_namespace = window, js_name = svPick)]
        pub fn pick();
        /// Give the user a file.
        #[wasm_bindgen(js_namespace = window, js_name = svSave)]
        pub fn save(name: &str, data: &[u8]);
        #[wasm_bindgen(js_namespace = window, js_name = svKeep)]
        fn keep(name: &str, text: Option<String>);
        #[wasm_bindgen(js_namespace = window, js_name = svRecall)]
        fn recall(name: &str) -> Option<String>;
    }

    thread_local! {
        static INBOX: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
        static CTX: RefCell<Option<egui::Context>> = const { RefCell::new(None) };
    }

    /// A log the user (or the page) opened.
    #[wasm_bindgen]
    pub fn sv_open(name: String, data: Vec<u8>) {
        let _ = fs::write(&name, data);
        INBOX.with_borrow_mut(|b| b.push(name.into()));
        CTX.with_borrow(|c| {
            if let Some(c) = c {
                c.request_repaint();
            }
        });
    }

    pub fn opened() -> Option<PathBuf> {
        INBOX.with_borrow_mut(|b| b.pop())
    }

    #[wasm_bindgen]
    pub async fn sv_start(canvas: web_sys::HtmlCanvasElement) -> Result<(), JsValue> {
        let make: eframe::AppCreator<'static> = Box::new(|cc| {
            CTX.set(Some(cc.egui_ctx.clone()));
            crate::theme::fonts(&cc.egui_ctx);
            Ok(Box::new(crate::App::new(None)))
        });
        eframe::WebRunner::new().start(canvas, eframe::WebOptions::default(), make).await
    }

    pub mod fs {
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::io::{Cursor, Error, ErrorKind, Result, Seek, SeekFrom, Write};
        use std::path::{Path, PathBuf};

        thread_local! {
            static FILES: RefCell<HashMap<PathBuf, Vec<u8>>> = RefCell::new(HashMap::new());
            /// Files written since `take_written`.
            static WRITTEN: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
        }

        fn missing() -> Error {
            Error::from(ErrorKind::NotFound)
        }

        /// Settings and annotations are kept by the browser.
        fn kept(p: &Path) -> bool {
            p.extension().is_some_and(|e| e == "txt" || e == "annot")
        }

        pub fn take_written() -> Vec<PathBuf> {
            WRITTEN.take()
        }

        pub fn read(p: impl AsRef<Path>) -> Result<Vec<u8>> {
            FILES.with_borrow(|f| f.get(p.as_ref()).cloned()).ok_or_else(missing)
        }

        pub fn read_to_string(p: impl AsRef<Path>) -> Result<String> {
            let p = p.as_ref();
            match read(p) {
                Ok(b) => String::from_utf8(b).map_err(|_| Error::from(ErrorKind::InvalidData)),
                Err(e) => super::recall(&p.to_string_lossy()).ok_or(e),
            }
        }

        pub fn write(p: impl AsRef<Path>, data: impl AsRef<[u8]>) -> Result<()> {
            let (p, data) = (p.as_ref(), data.as_ref());
            if kept(p) {
                super::keep(&p.to_string_lossy(), Some(String::from_utf8_lossy(data).into_owned()));
            }
            WRITTEN.with_borrow_mut(|w| {
                w.retain(|q| q != p);
                w.push(p.into());
            });
            FILES.with_borrow_mut(|f| f.insert(p.into(), data.to_vec()));
            Ok(())
        }

        pub fn remove_file(p: impl AsRef<Path>) -> Result<()> {
            let p = p.as_ref();
            if kept(p) {
                super::keep(&p.to_string_lossy(), None);
            }
            WRITTEN.with_borrow_mut(|w| w.retain(|q| q != p));
            FILES.with_borrow_mut(|f| f.remove(p)).map(|_| ()).ok_or_else(missing)
        }

        pub fn rename(a: impl AsRef<Path>, b: impl AsRef<Path>) -> Result<()> {
            let data = read(&a)?;
            remove_file(a)?;
            write(b, data)
        }

        pub fn create_dir_all(_: impl AsRef<Path>) -> Result<()> {
            Ok(())
        }

        /// A file being written; it exists once this is dropped.
        pub struct File(PathBuf, Cursor<Vec<u8>>);

        impl File {
            pub fn create(p: impl AsRef<Path>) -> Result<File> {
                Ok(File(p.as_ref().into(), Cursor::default()))
            }
        }

        impl Write for File {
            fn write(&mut self, b: &[u8]) -> Result<usize> {
                self.1.write(b)
            }
            fn flush(&mut self) -> Result<()> {
                Ok(())
            }
        }

        impl Seek for File {
            fn seek(&mut self, to: SeekFrom) -> Result<u64> {
                self.1.seek(to)
            }
        }

        impl Drop for File {
            fn drop(&mut self) {
                let _ = write(&self.0, self.1.get_ref());
            }
        }
    }

    pub mod thread {
        pub struct JoinHandle<T>(T);

        impl<T> JoinHandle<T> {
            pub fn is_finished(&self) -> bool {
                true
            }
            pub fn join(self) -> std::thread::Result<T> {
                Ok(self.0)
            }
        }

        pub fn spawn<T>(f: impl FnOnce() -> T) -> JoinHandle<T> {
            JoinHandle(f())
        }
    }
}
