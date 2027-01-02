//! Stable boundary between platform event loops and the native painting desk.
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
    Cancel,
    Hover,
    Leave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Pen,
    Eraser,
    Mouse,
    Finger,
}

/// Physical client pixels. Monotonic microseconds, radians in a y-down view.
/// Buttons: bit 0 contact/left, bit 1 barrel/right, bit 2 middle, bit 3 secondary barrel.
#[derive(Debug, Clone, Copy)]
pub struct Pointer {
    pub id: u64,
    pub phase: Phase,
    pub source: Source,
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub azimuth: f32,
    pub time_us: u64,
    pub buttons: u32,
}

pub enum Event {
    Pointer(Pointer),
    /// Position in physical pixels, scroll in logical points.
    Scroll {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    Ui(egui::Event),
    Modifiers(egui::Modifiers),
    Focus(bool),
    WindowState {
        custom: bool,
        maximized: bool,
        fullscreen: bool,
    },
    Close,
    RefreshHz(f32),
    /// Platform thermal status, 0 normal through 6 imminent shutdown.
    ThermalLevel(u8),
    /// OS power saver, independent of temperature and battery percentage.
    PowerSaver(bool),
    MemoryBudget {
        available_mib: u32,
        total_mib: u32,
        low: bool,
    },
    MemoryPressure,
    Interrupted,
    Pause,
    Resume,
    Back,
    /// Path to an imported file. The original is always read-only to the application.
    Open(PathBuf),
    /// Validated private staging copy, deliberately separate from file picker callbacks.
    AndroidCopy(PathBuf),
    /// Only files explicitly selected in a multi-document picker. Empty on cancellation.
    BatchFiles(Vec<PathBuf>),
    OpenCancelled,
    /// Result of a Save As dialog. None indicates cancellation.
    SavePath(Option<PathBuf>),
    Paste(String),
    /// A one-time in-memory camera result. Never persist or log this.
    Pairing(Option<String>),
    Status(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowOp {
    Minimize,
    ToggleMaximize,
    ToggleFullscreen,
    StartDrag,
    Cursor(egui::CursorIcon),
}

pub enum Request {
    Window(WindowOp),
    /// Notify once on crossing the adapter limit. A normal resize reactivates the surface.
    WindowLimit(u32),
    Open,
    /// Explicit request for the Android legacy recovery browser.
    RestoreAndroid,
    /// Return exactly one issued copy to the Android cache owner. Never a source file.
    ReleaseAndroidCopy(PathBuf),
    /// 0 retains the existing policy, 1 matches the full workbench, 2 the independent studio.
    TouchPolicy { profile: u8, palm: bool },
    OpenBatch,
    PickDirectory {
        title: String,
    },
    SaveAs {
        name: String,
    },
    /// Android: export an already-written file via SAF. Windows may show its location.
    Share(PathBuf),
    /// Sent only by a user action on a completed, local PSD/PSB copy.
    EditPsd {path:PathBuf,editor:u8,choose:bool},
    /// Positive identifiers belong to exactly one focused text editor.
    /// Zero closes the input session. The caret is physical [x,y,w,h].
    Keyboard { session: u32, caret: [i32; 4], sensitive: bool },
    /// Android: move the visible line above the IME without restarting input.
    /// Vertical surface pixels only, including for protected fields.
    EditorLine { session: u32, top: i32, height: i32 },
    Copy(String),
    Paste,
    ScanPairing,
    /// Only emitted once the close policy is satisfied.
    Exit,
}
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Request")
            .field(&std::mem::discriminant(self))
            .finish()
    }
}

// App::new(data: PathBuf, android: bool, font: Option<Vec<u8>>) -> Self
// unsafe App::attach(&mut self, display: RawDisplayHandle, window: RawWindowHandle,
//                    width: u32, height: u32, scale: f32) -> Result<(), String>
// App::resize(&mut self, width: u32, height: u32, scale: f32)
// App::detach(&mut self)          // before window is destroyed
// App::event(&mut self, event: Event)
// App::frame(&mut self) -> Result<Option<std::time::Duration>, String>
//   None: sleep until the next event. Some(0): request next display frame.
// App::take_requests(&mut self) -> Vec<Request>
// All App methods must be called serially on the owning thread.
