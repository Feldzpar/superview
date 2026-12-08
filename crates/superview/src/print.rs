//! Printing through the Windows print system: the standard Print dialog picks the printer
//! (and copies), then each page is rendered at the printer's resolution and sent in bands.

use crate::export::{Job, Progress};

/// A printer chosen in the Print dialog.
pub struct Printer {
    #[cfg(windows)]
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    /// Printable area in device pixels and the device resolution.
    pub width_px: i32,
    pub height_px: i32,
    pub dpi_x: i32,
    pub dpi_y: i32,
    pub copies: usize,
    /// Write to a file instead of the printer ("FILE:" asks for its name).
    pub output: Option<String>,
    /// The printer's settings (DEVMODE), for continuous paper.
    devmode: Vec<u8>,
}

// the device context is only used from one thread at a time
unsafe impl Send for Printer {}

/// How the log is laid out on paper.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    /// Fit the log width to the printable width (otherwise true size × `scale`).
    pub fit_width: bool,
    /// Horizontal scale in percent of true size (PDSView "Horizontal Scale (%)").
    pub scale: f32,
    /// One page as long as the log, for roll paper ("Continuous Printing").
    pub continuous: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Layout { fit_width: true, scale: 100.0, continuous: false }
    }
}

impl Printer {
    /// Show the Windows Print dialog. None if cancelled.
    #[cfg(windows)]
    pub fn choose() -> Option<Printer> {
        use windows_sys::Win32::UI::Controls::Dialogs::*;
        unsafe {
            let mut pd: PRINTDLGW = std::mem::zeroed();
            pd.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
            pd.Flags = PD_RETURNDC | PD_NOSELECTION | PD_NOPAGENUMS;
            pd.nCopies = 1;
            if PrintDlgW(&mut pd) == 0 || pd.hDC.is_null() {
                return None;
            }
            let mut devmode = vec![];
            if !pd.hDevMode.is_null() {
                use windows_sys::Win32::System::Memory::*;
                let p = GlobalLock(pd.hDevMode) as *const u8;
                if !p.is_null() {
                    devmode = std::slice::from_raw_parts(p, GlobalSize(pd.hDevMode)).to_vec();
                    GlobalUnlock(pd.hDevMode);
                }
            }
            let output = (pd.Flags & PD_PRINTTOFILE != 0).then(|| "FILE:".to_string());
            Some(Printer::new(pd.hDC, pd.nCopies.max(1) as usize, output, devmode))
        }
    }

    /// A printer by name, for the command line.
    #[cfg(windows)]
    pub fn named(name: &str, copies: usize, output: Option<String>) -> Option<Printer> {
        use windows_sys::Win32::Graphics::{Gdi::*, Printing::*};
        let w: Vec<u16> = name.encode_utf16().chain([0]).collect();
        unsafe {
            let mut h = std::mem::zeroed();
            let mut devmode = vec![];
            if OpenPrinterW(w.as_ptr(), &mut h, std::ptr::null()) != 0 {
                let n = DocumentPropertiesW(std::ptr::null_mut(), h, w.as_ptr(), std::ptr::null_mut(), std::ptr::null(), 0);
                devmode = vec![0u8; n.max(0) as usize];
                DocumentPropertiesW(std::ptr::null_mut(), h, w.as_ptr(), devmode.as_mut_ptr() as *mut _, std::ptr::null(), 2);
                ClosePrinter(h);
            }
            let hdc = CreateDCW(std::ptr::null(), w.as_ptr(), std::ptr::null(), std::ptr::null());
            (!hdc.is_null()).then(|| Printer::new(hdc, copies, output, devmode))
        }
    }

    #[cfg(not(windows))]
    pub fn named(_name: &str, _copies: usize, _output: Option<String>) -> Option<Printer> {
        None
    }

    #[cfg(windows)]
    fn new(hdc: windows_sys::Win32::Graphics::Gdi::HDC, copies: usize, output: Option<String>, devmode: Vec<u8>) -> Printer {
        let mut p = Printer { hdc, width_px: 0, height_px: 0, dpi_x: 0, dpi_y: 0, copies, output, devmode };
        p.measure();
        p
    }

    #[cfg(windows)]
    fn measure(&mut self) {
        use windows_sys::Win32::Graphics::Gdi::*;
        let cap = |i: u32| unsafe { GetDeviceCaps(self.hdc, i as i32) };
        (self.width_px, self.height_px, self.dpi_x, self.dpi_y) = (cap(HORZRES), cap(VERTRES), cap(LOGPIXELSX), cap(LOGPIXELSY));
    }

    /// Ask for a page `inches` long. Printers that only take fixed sheets keep their own size.
    #[cfg(windows)]
    fn set_length(&mut self, inches: f32) {
        use windows_sys::Win32::Graphics::Gdi::*;
        if self.devmode.len() < std::mem::size_of::<DEVMODEW>() {
            return;
        }
        unsafe {
            let cap = |i: u32| GetDeviceCaps(self.hdc, i as i32) as f32;
            let margins = (cap(PHYSICALHEIGHT) - cap(VERTRES)) / cap(LOGPIXELSY);
            let width = cap(PHYSICALWIDTH) / cap(LOGPIXELSX);
            // the buffer is not aligned for a DEVMODEW
            let mut dm: DEVMODEW = std::ptr::read_unaligned(self.devmode.as_ptr() as *const _);
            let paper = &mut dm.Anonymous1.Anonymous1;
            paper.dmPaperSize = 256; // a size of its own
            paper.dmPaperLength = ((inches + margins) * 254.0).ceil().clamp(250.0, 32767.0) as i16;
            paper.dmPaperWidth = (width * 254.0).round() as i16;
            dm.dmFields |= DM_PAPERSIZE | DM_PAPERLENGTH | DM_PAPERWIDTH;
            let mut buf = self.devmode.clone();
            std::ptr::write_unaligned(buf.as_mut_ptr() as *mut _, dm);
            let old = (self.width_px, self.height_px);
            ResetDCW(self.hdc, buf.as_ptr() as *const _);
            self.measure();
            let want = inches * self.dpi_y as f32;
            if self.width_px < old.0 * 98 / 100 || (self.height_px <= old.1 && (self.height_px as f32) < want * 0.98) {
                // refused: the driver fell back to a sheet of its own choice
                ResetDCW(self.hdc, self.devmode.as_ptr() as *const _);
            }
        }
        self.measure();
    }

    #[cfg(not(windows))]
    pub fn choose() -> Option<Printer> {
        None
    }

    fn zoom(&self, job_width: f32, layout: Layout) -> f32 {
        if layout.fit_width {
            self.width_px as f32 / job_width.max(1.0)
        } else {
            self.dpi_x as f32 / 200.0 * layout.scale / 100.0
        }
    }

    /// Print the job's range. Runs on a worker thread.
    #[cfg(windows)]
    pub fn print(mut self, job: &Job, layout: Layout, title: &str, progress: &Progress) -> Result<usize, String> {
        use pds_core::{FontLibrary, Renderer, View};
        use std::sync::atomic::Ordering;
        use windows_sys::Win32::Graphics::Gdi::*;
        use windows_sys::Win32::Storage::Xps::*;
        let hdc = self.hdc;
        if layout.continuous {
            let zoom = self.zoom(job.width, layout) / self.dpi_x as f32;
            self.set_length((job.y1 - job.y0) * zoom);
        }
        let zoom_x = self.zoom(job.width, layout);
        let zoom_y = zoom_x * self.dpi_y as f32 / self.dpi_x as f32;
        let page_units = self.height_px as f32 / zoom_y;
        let total = job.y1 - job.y0;
        let pages = (total / page_units).ceil().max(1.0) as usize;
        let w_px = ((job.width * zoom_x).round() as i32).clamp(1, self.width_px.max(1));
        let mut fonts = FontLibrary::new(job.font_set);
        let mut r = Renderer::default();
        r.anti_alias = !job.crisp;
        r.font_weight_px = job.font_weight_px;
        let name: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let file: Option<Vec<u16>> = self.output.as_ref().map(|o| o.encode_utf16().chain(std::iter::once(0)).collect());
        let result = unsafe {
            let di = DOCINFOW { cbSize: std::mem::size_of::<DOCINFOW>() as i32, lpszDocName: name.as_ptr(), lpszOutput: file.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()), lpszDatatype: std::ptr::null(), fwType: 0 };
            if StartDocW(hdc, &di) <= 0 {
                DeleteDC(hdc);
                return Err("the printer refused the job".into());
            }
            SetStretchBltMode(hdc, HALFTONE);
            let mut err = None;
            let all = pages * self.copies;
            'pages: for (sheet, pg) in (0..self.copies).flat_map(|_| 0..pages).enumerate() {
                if StartPage(hdc) <= 0 {
                    err = Some("the printer refused a page".to_string());
                    break;
                }
                let py0 = job.y0 + pg as f32 * page_units;
                let py1 = (py0 + page_units).min(job.y1);
                let h_px = (((py1 - py0) * zoom_y).round() as i32).clamp(1, self.height_px.max(1));
                // render and send in bands, so a page never needs a page-sized bitmap
                let band = 512;
                let mut y = 0;
                while y < h_px {
                    if progress.cancel.load(Ordering::Relaxed) {
                        AbortDoc(hdc);
                        err = Some("cancelled".into());
                        break 'pages;
                    }
                    let bh = band.min(h_px - y);
                    // render at the horizontal zoom; the band covers bh device rows
                    let view = View { x0: 0.0, y0: py0 + y as f32 / zoom_y, zoom: zoom_x, width: w_px as u32, height: ((bh as f32) * zoom_x / zoom_y).ceil().max(1.0) as u32 };
                    let Some(mut pix) = tiny_skia::Pixmap::new(view.width, view.height) else { break };
                    r.render(&job.scene, &mut fonts, &view, &mut pix);
                    r.draw_items(&job.overlay, &mut fonts, &view, &mut pix);
                    // 24-bit BGR, rows padded to 4 bytes, top-down
                    let stride = ((view.width * 3 + 3) / 4 * 4) as usize;
                    let mut bits = vec![255u8; stride * view.height as usize];
                    for (row, chunk) in pix.data().chunks_exact(view.width as usize * 4).enumerate() {
                        for (i, p) in chunk.chunks_exact(4).enumerate() {
                            let o = row * stride + i * 3;
                            bits[o] = p[2];
                            bits[o + 1] = p[1];
                            bits[o + 2] = p[0];
                        }
                    }
                    let mut bmi: BITMAPINFO = std::mem::zeroed();
                    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                    bmi.bmiHeader.biWidth = view.width as i32;
                    bmi.bmiHeader.biHeight = -(view.height as i32);
                    bmi.bmiHeader.biPlanes = 1;
                    bmi.bmiHeader.biBitCount = 24;
                    bmi.bmiHeader.biCompression = BI_RGB;
                    StretchDIBits(hdc, 0, y, w_px, bh, 0, 0, view.width as i32, view.height as i32, bits.as_ptr() as *const _, &bmi, DIB_RGB_COLORS, SRCCOPY);
                    y += bh;
                }
                if EndPage(hdc) <= 0 {
                    err = Some("the printer refused a page".to_string());
                    break;
                }
                progress.done.store(((sheet + 1) * 1000 / all) as u32, Ordering::Relaxed);
            }
            if err.is_none() {
                EndDoc(hdc);
            }
            DeleteDC(hdc);
            err
        };
        match result {
            None => Ok(pages * self.copies),
            Some(e) => Err(e),
        }
    }

    #[cfg(not(windows))]
    pub fn print(self, _job: &Job, _layout: Layout, _title: &str, _progress: &Progress) -> Result<usize, String> {
        Err("printing is only available on Windows".into())
    }
}
