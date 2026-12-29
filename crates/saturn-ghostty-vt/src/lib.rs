//! Safe Rust bindings to `libghostty-vt` for Saturn's terminal engine.
//!
//! When `libghostty-vt` is not found at build time, this crate compiles cleanly
//! with `AVAILABLE = false` so Saturn falls back to its built-in `vt100` engine.

#[cfg(has_ghostty_vt)]
mod ffi;

pub const AVAILABLE: bool = cfg!(has_ghostty_vt);

pub type PngDecoder = fn(&[u8]) -> Option<(u32, u32, Vec<u8>)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CursorStyle {
    #[default]
    Block,
    Bar,
    Underline,
    Hollow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct CursorInfo {
    pub row: u16,
    pub col: u16,
    pub visible: bool,
    pub style: CursorStyle,
    pub blinking: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Scrollbar {
    pub total: u64,
    pub offset: u64,
    pub len: u64,
}

impl Scrollbar {
    pub fn scrollback_lines(self) -> usize {
        self.total.saturating_sub(self.offset.saturating_add(self.len)) as usize
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellWide {
    Narrow,
    Wide,
    SpacerTail,
    SpacerHead,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    pub fg: Option<[u8; 3]>,
    pub bg: Option<[u8; 3]>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
    pub invisible: bool,
    pub strikethrough: bool,
    pub wide: CellWide,
    pub has_hyperlink: bool,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub cells: Vec<Cell>,
    pub wrapped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Rgb,
    Rgba,
    GrayAlpha,
    Gray,
}

#[derive(Clone, Debug)]
pub struct ImagePlacement {
    pub image_id: u32,
    pub placement_id: u32,
    pub generation: u64,
    pub z_index: i32,
    pub viewport_col: i32,
    pub viewport_row: i32,
    pub x_offset: u32,
    pub y_offset: u32,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub grid_cols: u32,
    pub grid_rows: u32,
    pub source_x: u32,
    pub source_y: u32,
    pub source_width: u32,
    pub source_height: u32,
    pub image_width: u32,
    pub image_height: u32,
    pub format: ImageFormat,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub rows: u16,
    pub cols: u16,
    pub lines: Vec<Row>,
    pub cursor: CursorInfo,
    pub kitty_generation: u64,
    pub placements: Vec<ImagePlacement>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub super_key: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCode {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Insert,
    Delete,
    PageUp,
    PageDown,
    Enter,
    Tab,
    Backspace,
    Escape,
    Space,
    Function(u8),
    AsciiLetter(u8),
    Unidentified,
}

#[derive(Clone, Copy, Debug)]
pub struct KeyInput<'a> {
    pub code: KeyCode,
    pub mods: Modifiers,
    pub utf8: Option<&'a str>,
    pub unshifted: Option<char>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    WheelUp,
    WheelDown,
}

#[derive(Clone, Copy, Debug)]
pub struct MouseInput {
    pub action: MouseAction,
    pub button: Option<MouseButton>,
    pub mods: Modifiers,
    pub x_px: f32,
    pub y_px: f32,
    pub any_button_pressed: bool,
}

pub fn parse_color(value: &str) -> Option<[u8; 3]> {
    #[cfg(has_ghostty_vt)]
    {
        let mut rgb = ffi::GhosttyColorRgb::default();
        let r = unsafe {
            ffi::ghostty_color_parse(value.as_ptr().cast(), value.len(), &mut rgb)
        };
        if r == ffi::GHOSTTY_SUCCESS {
            return Some([rgb.r, rgb.g, rgb.b]);
        }
    }
    parse_hex_rgb(value)
}

pub fn parse_palette_entry(value: &str) -> Option<(u8, [u8; 3])> {
    #[cfg(has_ghostty_vt)]
    {
        let mut idx = 0u8;
        let mut rgb = ffi::GhosttyColorRgb::default();
        let r = unsafe {
            ffi::ghostty_color_parse_palette_entry(
                value.as_ptr().cast(),
                value.len(),
                &mut idx,
                &mut rgb,
            )
        };
        if r == ffi::GHOSTTY_SUCCESS {
            return Some((idx, [rgb.r, rgb.g, rgb.b]));
        }
    }
    let (idx_s, col_s) = value.split_once('=')?;
    let idx: u8 = idx_s.trim().parse().ok()?;
    let rgb = parse_hex_rgb(col_s.trim())?;
    Some((idx, rgb))
}

fn parse_hex_rgb(s: &str) -> Option<[u8; 3]> {
    let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

#[cfg(has_ghostty_vt)]
mod imp {
    use super::*;
    use core::ffi::{c_char, c_int, c_void};
    use std::sync::OnceLock;

    static PNG_DECODER: OnceLock<PngDecoder> = OnceLock::new();
    const XTVERSION: &[u8] = b"saturn (libghostty-vt)";

    unsafe extern "C" fn decode_png_trampoline(
        _userdata: *mut c_void,
        allocator: *const ffi::GhosttyAllocator,
        data: *const u8,
        data_len: usize,
        out: *mut ffi::GhosttySysImage,
    ) -> bool {
        if data.is_null() || out.is_null() || data_len == 0 {
            return false;
        }
        let Some(decoder) = PNG_DECODER.get() else {
            return false;
        };
        let bytes = unsafe { std::slice::from_raw_parts(data, data_len) };
        let Some((w, h, rgba)) = decoder(bytes) else {
            return false;
        };
        if w == 0 || h == 0 || rgba.len() != (w as usize).saturating_mul(h as usize).saturating_mul(4) {
            return false;
        }
        let dst = unsafe { ffi::ghostty_alloc(allocator, rgba.len()) };
        if dst.is_null() {
            return false;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(rgba.as_ptr(), dst, rgba.len());
            (*out).width = w;
            (*out).height = h;
            (*out).data = dst;
            (*out).data_len = rgba.len();
        }
        true
    }

    pub fn install_png_decoder(decoder: PngDecoder) {
        let _ = PNG_DECODER.set(decoder);
        unsafe {
            let f: ffi::GhosttySysDecodePngFn = decode_png_trampoline;
            let _ = ffi::ghostty_sys_set(ffi::GHOSTTY_SYS_OPT_DECODE_PNG, f as *const c_void);
        }
    }

    pub fn version() -> Option<String> {
        let mut s = ffi::GhosttyString {
            ptr: std::ptr::null(),
            len: 0,
        };
        let r = unsafe {
            ffi::ghostty_build_info(
                ffi::GHOSTTY_BUILD_INFO_VERSION_STRING,
                (&mut s as *mut ffi::GhosttyString).cast(),
            )
        };
        if r == ffi::GHOSTTY_SUCCESS && !s.ptr.is_null() {
            let bytes = unsafe { std::slice::from_raw_parts(s.ptr, s.len) };
            return Some(String::from_utf8_lossy(bytes).into_owned());
        }
        None
    }

    pub fn kitty_graphics_supported() -> bool {
        let mut v = false;
        let r = unsafe {
            ffi::ghostty_build_info(
                ffi::GHOSTTY_BUILD_INFO_KITTY_GRAPHICS,
                (&mut v as *mut bool).cast(),
            )
        };
        r == ffi::GHOSTTY_SUCCESS && v
    }

    struct Callbacks {
        writes: Vec<u8>,
        dark_scheme: bool,
        cols: u16,
        rows: u16,
        cell_w_px: u32,
        cell_h_px: u32,
    }

    unsafe extern "C" fn on_write_pty(
        _terminal: ffi::GhosttyTerminal,
        userdata: *mut c_void,
        data: *const u8,
        len: usize,
    ) {
        if userdata.is_null() || data.is_null() || len == 0 {
            return;
        }
        let cb = unsafe { &mut *(userdata as *mut Callbacks) };
        let slice = unsafe { std::slice::from_raw_parts(data, len) };
        cb.writes.extend_from_slice(slice);
    }

    unsafe extern "C" fn on_xtversion(
        _terminal: ffi::GhosttyTerminal,
        _userdata: *mut c_void,
    ) -> ffi::GhosttyString {
        ffi::GhosttyString {
            ptr: XTVERSION.as_ptr(),
            len: XTVERSION.len(),
        }
    }

    unsafe extern "C" fn on_size(
        _terminal: ffi::GhosttyTerminal,
        userdata: *mut c_void,
        out: *mut ffi::GhosttySizeReportSize,
    ) -> bool {
        if userdata.is_null() || out.is_null() {
            return false;
        }
        let cb = unsafe { &*(userdata as *const Callbacks) };
        unsafe {
            *out = ffi::GhosttySizeReportSize {
                rows: cb.rows,
                columns: cb.cols,
                cell_width: cb.cell_w_px.max(1),
                cell_height: cb.cell_h_px.max(1),
            };
        }
        true
    }

    unsafe extern "C" fn on_color_scheme(
        _terminal: ffi::GhosttyTerminal,
        userdata: *mut c_void,
        out: *mut c_int,
    ) -> bool {
        if userdata.is_null() || out.is_null() {
            return false;
        }
        let cb = unsafe { &*(userdata as *const Callbacks) };
        unsafe {
            *out = if cb.dark_scheme {
                ffi::GHOSTTY_COLOR_SCHEME_DARK
            } else {
                ffi::GHOSTTY_COLOR_SCHEME_LIGHT
            };
        }
        true
    }

    unsafe extern "C" fn on_device_attributes(
        _terminal: ffi::GhosttyTerminal,
        _userdata: *mut c_void,
        out: *mut ffi::GhosttyDeviceAttributes,
    ) -> bool {
        if out.is_null() {
            return false;
        }
        // VT220 (62) with ANSI color (22), selective erase (6), etc.
        let mut features = [0u16; 64];
        features[0] = 22;
        unsafe {
            *out = ffi::GhosttyDeviceAttributes {
                primary: ffi::GhosttyDeviceAttributesPrimary {
                    conformance_level: 62,
                    features,
                    num_features: 1,
                },
                secondary: ffi::GhosttyDeviceAttributesSecondary {
                    device_type: 1,
                    firmware_version: 10,
                    rom_cartridge: 0,
                },
                tertiary: ffi::GhosttyDeviceAttributesTertiary { unit_id: 0 },
            };
        }
        true
    }

    pub struct Terminal {
        raw: ffi::GhosttyTerminal,
        render_state: ffi::GhosttyRenderState,
        row_iter: ffi::GhosttyRenderStateRowIterator,
        row_cells: ffi::GhosttyRenderStateRowCells,
        key_encoder: ffi::GhosttyKeyEncoder,
        key_event: ffi::GhosttyKeyEvent,
        mouse_encoder: ffi::GhosttyMouseEncoder,
        mouse_event: ffi::GhosttyMouseEvent,
        placement_iter: ffi::GhosttyKittyGraphicsPlacementIterator,
        callbacks: Box<Callbacks>,
        kitty_enabled: bool,
    }

    // Safety: Every opaque handle is exclusively owned by this Terminal instance
    // and only accessed via `&mut self` or `&self` without interior cross-thread sharing.
    unsafe impl Send for Terminal {}

    impl Drop for Terminal {
        fn drop(&mut self) {
            // Free terminal first so no callbacks can fire referencing `self.callbacks`.
            unsafe {
                ffi::ghostty_terminal_free(self.raw);
                ffi::ghostty_render_state_row_cells_free(self.row_cells);
                ffi::ghostty_render_state_row_iterator_free(self.row_iter);
                ffi::ghostty_render_state_free(self.render_state);
                ffi::ghostty_key_event_free(self.key_event);
                ffi::ghostty_key_encoder_free(self.key_encoder);
                ffi::ghostty_mouse_event_free(self.mouse_event);
                ffi::ghostty_mouse_encoder_free(self.mouse_encoder);
                ffi::ghostty_kitty_graphics_placement_iterator_free(self.placement_iter);
            }
        }
    }

    impl Terminal {
        pub fn new(
            cols: u16,
            rows: u16,
            cell_w_px: u32,
            cell_h_px: u32,
            scrollback_bytes: usize,
        ) -> Result<Self, String> {
            let cols = cols.max(2);
            let rows = rows.max(1);
            let cell_w_px = cell_w_px.max(1);
            let cell_h_px = cell_h_px.max(1);
            let mut raw = std::ptr::null_mut();
            let mut render_state = std::ptr::null_mut();
            let mut row_iter = std::ptr::null_mut();
            let mut row_cells = std::ptr::null_mut();
            let mut key_encoder = std::ptr::null_mut();
            let mut key_event = std::ptr::null_mut();
            let mut mouse_encoder = std::ptr::null_mut();
            let mut mouse_event = std::ptr::null_mut();
            let mut placement_iter = std::ptr::null_mut();

            unsafe {
                let check = |r: ffi::GhosttyResult, label: &str| -> Result<(), String> {
                    if r == ffi::GHOSTTY_SUCCESS {
                        Ok(())
                    } else {
                        Err(format!("libghostty-vt {label} failed ({r})"))
                    }
                };
                if let Err(e) = check(ffi::ghostty_terminal_new(std::ptr::null(), &mut raw, cols, rows), "terminal_new")
                    .and_then(|_| check(ffi::ghostty_render_state_new(std::ptr::null(), &mut render_state), "render_state_new"))
                    .and_then(|_| check(ffi::ghostty_render_state_row_iterator_new(std::ptr::null(), &mut row_iter), "row_iterator_new"))
                    .and_then(|_| check(ffi::ghostty_render_state_row_cells_new(std::ptr::null(), &mut row_cells), "row_cells_new"))
                    .and_then(|_| check(ffi::ghostty_key_encoder_new(std::ptr::null(), &mut key_encoder), "key_encoder_new"))
                    .and_then(|_| check(ffi::ghostty_key_event_new(std::ptr::null(), &mut key_event), "key_event_new"))
                    .and_then(|_| check(ffi::ghostty_mouse_encoder_new(std::ptr::null(), &mut mouse_encoder), "mouse_encoder_new"))
                    .and_then(|_| check(ffi::ghostty_mouse_event_new(std::ptr::null(), &mut mouse_event), "mouse_event_new"))
                    .and_then(|_| check(ffi::ghostty_kitty_graphics_placement_iterator_new(std::ptr::null(), &mut placement_iter), "placement_iterator_new"))
                {
                    ffi::ghostty_terminal_free(raw);
                    ffi::ghostty_render_state_row_cells_free(row_cells);
                    ffi::ghostty_render_state_row_iterator_free(row_iter);
                    ffi::ghostty_render_state_free(render_state);
                    ffi::ghostty_key_event_free(key_event);
                    ffi::ghostty_key_encoder_free(key_encoder);
                    ffi::ghostty_mouse_event_free(mouse_event);
                    ffi::ghostty_mouse_encoder_free(mouse_encoder);
                    ffi::ghostty_kitty_graphics_placement_iterator_free(placement_iter);
                    return Err(e);
                }

                let mut callbacks = Box::new(Callbacks {
                    writes: Vec::new(),
                    dark_scheme: true,
                    cols,
                    rows,
                    cell_w_px,
                    cell_h_px,
                });
                let ud = (&mut *callbacks as *mut Callbacks).cast::<c_void>();
                let _ = ffi::ghostty_terminal_set(raw, ffi::GHOSTTY_TERMINAL_OPT_USERDATA, ud);
                let _ = ffi::ghostty_terminal_set(
                    raw,
                    ffi::GHOSTTY_TERMINAL_OPT_WRITE_PTY,
                    (on_write_pty as ffi::GhosttyTerminalWritePtyFn) as *const c_void,
                );
                let _ = ffi::ghostty_terminal_set(
                    raw,
                    ffi::GHOSTTY_TERMINAL_OPT_XTVERSION,
                    (on_xtversion as ffi::GhosttyTerminalXtversionFn) as *const c_void,
                );
                let _ = ffi::ghostty_terminal_set(
                    raw,
                    ffi::GHOSTTY_TERMINAL_OPT_SIZE,
                    (on_size as ffi::GhosttyTerminalSizeFn) as *const c_void,
                );
                let _ = ffi::ghostty_terminal_set(
                    raw,
                    ffi::GHOSTTY_TERMINAL_OPT_COLOR_SCHEME,
                    (on_color_scheme as ffi::GhosttyTerminalColorSchemeFn) as *const c_void,
                );
                let _ = ffi::ghostty_terminal_set(
                    raw,
                    ffi::GHOSTTY_TERMINAL_OPT_DEVICE_ATTRIBUTES,
                    (on_device_attributes as ffi::GhosttyTerminalDeviceAttributesFn) as *const c_void,
                );
                // Security invariant: never install GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE (OSC 52).

                let sb = scrollback_bytes.max(64 * 1024);
                let _ = ffi::ghostty_terminal_set(
                    raw,
                    ffi::GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES,
                    (&sb as *const usize).cast(),
                );
                let _ = ffi::ghostty_terminal_resize(raw, cols, rows, cell_w_px, cell_h_px);

                let kitty_enabled = kitty_graphics_supported();
                if kitty_enabled {
                    let limit: u64 = 64 * 1024 * 1024;
                    let _ = ffi::ghostty_terminal_set(
                        raw,
                        ffi::GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT,
                        (&limit as *const u64).cast(),
                    );
                }

                Ok(Self {
                    raw,
                    render_state,
                    row_iter,
                    row_cells,
                    key_encoder,
                    key_event,
                    mouse_encoder,
                    mouse_event,
                    placement_iter,
                    callbacks,
                    kitty_enabled,
                })
            }
        }

        pub fn set_colors(
            &mut self,
            fg: [u8; 3],
            bg: [u8; 3],
            cursor: Option<[u8; 3]>,
            palette_16: Option<&[[u8; 3]; 16]>,
            dark: bool,
        ) {
            self.callbacks.dark_scheme = dark;
            let fg_c = ffi::GhosttyColorRgb { r: fg[0], g: fg[1], b: fg[2] };
            let bg_c = ffi::GhosttyColorRgb { r: bg[0], g: bg[1], b: bg[2] };
            unsafe {
                let _ = ffi::ghostty_terminal_set(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND,
                    (&fg_c as *const ffi::GhosttyColorRgb).cast(),
                );
                let _ = ffi::ghostty_terminal_set(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND,
                    (&bg_c as *const ffi::GhosttyColorRgb).cast(),
                );
                if let Some(cur) = cursor {
                    let cur_c = ffi::GhosttyColorRgb { r: cur[0], g: cur[1], b: cur[2] };
                    let _ = ffi::ghostty_terminal_set(
                        self.raw,
                        ffi::GHOSTTY_TERMINAL_OPT_COLOR_CURSOR,
                        (&cur_c as *const ffi::GhosttyColorRgb).cast(),
                    );
                }
                if let Some(p16) = palette_16 {
                    let mut pal = [ffi::GhosttyColorRgb::default(); 256];
                    ffi::ghostty_color_palette_default(pal.as_mut_ptr());
                    for (dst, src) in pal.iter_mut().take(16).zip(p16.iter()) {
                        *dst = ffi::GhosttyColorRgb { r: src[0], g: src[1], b: src[2] };
                    }
                    let _ = ffi::ghostty_terminal_set(
                        self.raw,
                        ffi::GHOSTTY_TERMINAL_OPT_COLOR_PALETTE,
                        pal.as_ptr().cast(),
                    );
                }
            }
        }

        pub fn set_cursor_style(&mut self, style: CursorStyle, blink: Option<bool>) {
            let s = match style {
                CursorStyle::Bar => ffi::GHOSTTY_TERMINAL_CURSOR_STYLE_BAR,
                CursorStyle::Block => ffi::GHOSTTY_TERMINAL_CURSOR_STYLE_BLOCK,
                CursorStyle::Underline => ffi::GHOSTTY_TERMINAL_CURSOR_STYLE_UNDERLINE,
                CursorStyle::Hollow => ffi::GHOSTTY_TERMINAL_CURSOR_STYLE_BLOCK_HOLLOW,
            };
            unsafe {
                let _ = ffi::ghostty_terminal_set(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_STYLE,
                    (&s as *const c_int).cast(),
                );
                if let Some(b) = blink {
                    let _ = ffi::ghostty_terminal_set(
                        self.raw,
                        ffi::GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_BLINK,
                        (&b as *const bool).cast(),
                    );
                }
            }
        }

        pub fn set_kitty_image_limit(&mut self, bytes: u64) {
            if !self.kitty_enabled {
                return;
            }
            unsafe {
                let _ = ffi::ghostty_terminal_set(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT,
                    (&bytes as *const u64).cast(),
                );
            }
        }

        pub fn feed(&mut self, data: &[u8]) {
            if data.is_empty() {
                return;
            }
            unsafe {
                ffi::ghostty_terminal_vt_write(self.raw, data.as_ptr(), data.len());
            }
        }

        pub fn take_pty_writes(&mut self) -> Vec<u8> {
            std::mem::take(&mut self.callbacks.writes)
        }

        pub fn clear_pty_writes(&mut self) {
            self.callbacks.writes.clear();
        }

        pub fn resize(&mut self, cols: u16, rows: u16, cell_w_px: u32, cell_h_px: u32) {
            let cols = cols.max(2);
            let rows = rows.max(1);
            let cell_w_px = cell_w_px.max(1);
            let cell_h_px = cell_h_px.max(1);
            self.callbacks.cols = cols;
            self.callbacks.rows = rows;
            self.callbacks.cell_w_px = cell_w_px;
            self.callbacks.cell_h_px = cell_h_px;
            unsafe {
                let _ = ffi::ghostty_terminal_resize(self.raw, cols, rows, cell_w_px, cell_h_px);
            }
        }

        pub fn size(&self) -> (u16, u16) {
            let mut cols = self.callbacks.cols;
            let mut rows = self.callbacks.rows;
            unsafe {
                let _ = ffi::ghostty_terminal_get(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_DATA_COLS,
                    (&mut cols as *mut u16).cast(),
                );
                let _ = ffi::ghostty_terminal_get(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_DATA_ROWS,
                    (&mut rows as *mut u16).cast(),
                );
            }
            (rows, cols)
        }

        /// Scroll the viewport by `delta` lines (negative = up into history, positive = down).
        pub fn scroll_delta(&mut self, delta: isize) {
            let behavior = ffi::GhosttyTerminalScrollViewport {
                tag: ffi::GHOSTTY_SCROLL_VIEWPORT_DELTA,
                value: ffi::GhosttyTerminalScrollViewportValue { delta },
            };
            unsafe {
                ffi::ghostty_terminal_scroll_viewport(self.raw, behavior);
            }
        }

        pub fn scroll_bottom(&mut self) {
            let behavior = ffi::GhosttyTerminalScrollViewport {
                tag: ffi::GHOSTTY_SCROLL_VIEWPORT_BOTTOM,
                value: ffi::GhosttyTerminalScrollViewportValue { delta: 0 },
            };
            unsafe {
                ffi::ghostty_terminal_scroll_viewport(self.raw, behavior);
            }
        }

        pub fn scrollbar(&self) -> Scrollbar {
            let mut sb = ffi::GhosttyTerminalScrollbar::default();
            unsafe {
                let _ = ffi::ghostty_terminal_get(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_DATA_SCROLLBAR,
                    (&mut sb as *mut ffi::GhosttyTerminalScrollbar).cast(),
                );
            }
            Scrollbar {
                total: sb.total,
                offset: sb.offset,
                len: sb.len,
            }
        }

        pub fn alternate_screen(&self) -> bool {
            let mut screen: c_int = ffi::GHOSTTY_TERMINAL_SCREEN_PRIMARY;
            unsafe {
                let _ = ffi::ghostty_terminal_get(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN,
                    (&mut screen as *mut c_int).cast(),
                );
            }
            screen == ffi::GHOSTTY_TERMINAL_SCREEN_ALTERNATE
        }

        pub fn mode(&self, value: u16, ansi: bool) -> bool {
            let mut cfg = ffi::GhosttyTerminalModeConfig {
                mode: ffi::ghostty_mode_new(value, ansi),
                value: false,
            };
            let r = unsafe {
                ffi::ghostty_terminal_get(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_DATA_MODE,
                    (&mut cfg as *mut ffi::GhosttyTerminalModeConfig).cast(),
                )
            };
            r == ffi::GHOSTTY_SUCCESS && cfg.value
        }

        pub fn bracketed_paste(&self) -> bool {
            self.mode(2004, false)
        }

        pub fn application_cursor(&self) -> bool {
            self.mode(1, false)
        }

        pub fn mouse_tracking(&self) -> bool {
            let mut active = false;
            let r = unsafe {
                ffi::ghostty_terminal_get(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING,
                    (&mut active as *mut bool).cast(),
                )
            };
            r == ffi::GHOSTTY_SUCCESS && active
        }

        pub fn kitty_keyboard_flags(&self) -> u8 {
            let mut flags = 0u8;
            let r = unsafe {
                ffi::ghostty_terminal_get(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_DATA_KITTY_KEYBOARD_FLAGS,
                    (&mut flags as *mut u8).cast(),
                )
            };
            if r == ffi::GHOSTTY_SUCCESS { flags } else { 0 }
        }

        pub fn title(&self) -> Option<String> {
            let mut s = ffi::GhosttyString {
                ptr: std::ptr::null(),
                len: 0,
            };
            let r = unsafe {
                ffi::ghostty_terminal_get(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_DATA_TITLE,
                    (&mut s as *mut ffi::GhosttyString).cast(),
                )
            };
            if r == ffi::GHOSTTY_SUCCESS && !s.ptr.is_null() && s.len > 0 {
                let bytes = unsafe { std::slice::from_raw_parts(s.ptr, s.len) };
                return Some(String::from_utf8_lossy(bytes).into_owned());
            }
            None
        }

        pub fn hyperlink_at(&self, row: u16, col: u16) -> Option<String> {
            let pt = ffi::GhosttyPoint {
                tag: ffi::GHOSTTY_POINT_TAG_VIEWPORT,
                value: ffi::GhosttyPointValue {
                    coordinate: ffi::GhosttyPointCoordinate {
                        x: col,
                        y: u32::from(row),
                    },
                },
            };
            let mut gref = ffi::GhosttyGridRef {
                size: std::mem::size_of::<ffi::GhosttyGridRef>(),
                node: std::ptr::null_mut(),
                x: 0,
                y: 0,
            };
            let r = unsafe { ffi::ghostty_terminal_grid_ref(self.raw, pt, &mut gref) };
            if r != ffi::GHOSTTY_SUCCESS || gref.node.is_null() {
                return None;
            }
            let mut buf = [0u8; 512];
            let mut out_len = 0usize;
            let r = unsafe {
                ffi::ghostty_grid_ref_hyperlink_uri(&gref, buf.as_mut_ptr(), buf.len(), &mut out_len)
            };
            if r == ffi::GHOSTTY_SUCCESS {
                if out_len == 0 {
                    return None;
                }
                return std::str::from_utf8(&buf[..out_len]).ok().map(str::to_owned);
            }
            if r == ffi::GHOSTTY_OUT_OF_SPACE && out_len > 0 && out_len <= 8192 {
                let mut dyn_buf = vec![0u8; out_len];
                let mut written = 0usize;
                let r2 = unsafe {
                    ffi::ghostty_grid_ref_hyperlink_uri(
                        &gref,
                        dyn_buf.as_mut_ptr(),
                        dyn_buf.len(),
                        &mut written,
                    )
                };
                if r2 == ffi::GHOSTTY_SUCCESS {
                    return std::str::from_utf8(&dyn_buf[..written])
                        .ok()
                        .map(str::to_owned);
                }
            }
            None
        }

        /// Copy decoded RGBA8 pixels for a stored Kitty image by `image_id`.
        pub fn image_rgba(&self, image_id: u32) -> Option<(u32, u32, u64, Vec<u8>)> {
            if !self.kitty_enabled {
                return None;
            }
            let mut graphics: ffi::GhosttyKittyGraphics = std::ptr::null_mut();
            let r = unsafe {
                ffi::ghostty_terminal_get(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS,
                    (&mut graphics as *mut ffi::GhosttyKittyGraphics).cast(),
                )
            };
            if r != ffi::GHOSTTY_SUCCESS || graphics.is_null() {
                return None;
            }
            let img = unsafe { ffi::ghostty_kitty_graphics_image(graphics, image_id) };
            if img.is_null() {
                return None;
            }
            let mut width = 0u32;
            let mut height = 0u32;
            let mut format: c_int = 0;
            let mut ptr: *const u8 = std::ptr::null();
            let mut len: usize = 0;
            let mut generation: u64 = 0;
            unsafe {
                let _ = ffi::ghostty_kitty_graphics_image_get(img, ffi::GHOSTTY_KITTY_IMAGE_DATA_WIDTH, (&mut width as *mut u32).cast());
                let _ = ffi::ghostty_kitty_graphics_image_get(img, ffi::GHOSTTY_KITTY_IMAGE_DATA_HEIGHT, (&mut height as *mut u32).cast());
                let _ = ffi::ghostty_kitty_graphics_image_get(img, ffi::GHOSTTY_KITTY_IMAGE_DATA_FORMAT, (&mut format as *mut c_int).cast());
                let _ = ffi::ghostty_kitty_graphics_image_get(img, ffi::GHOSTTY_KITTY_IMAGE_DATA_DATA_PTR, (&mut ptr as *mut *const u8).cast());
                let _ = ffi::ghostty_kitty_graphics_image_get(img, ffi::GHOSTTY_KITTY_IMAGE_DATA_DATA_LEN, (&mut len as *mut usize).cast());
                let _ = ffi::ghostty_kitty_graphics_image_get(img, ffi::GHOSTTY_KITTY_IMAGE_DATA_GENERATION, (&mut generation as *mut u64).cast());
            }
            if width == 0 || height == 0 || ptr.is_null() || len == 0 {
                return None;
            }
            let raw = unsafe { std::slice::from_raw_parts(ptr, len) };
            let px_count = (width as usize).checked_mul(height as usize)?;
            let rgba = match format {
                ffi::GHOSTTY_KITTY_IMAGE_FORMAT_RGBA => {
                    if raw.len() < px_count * 4 {
                        return None;
                    }
                    raw[..px_count * 4].to_vec()
                }
                ffi::GHOSTTY_KITTY_IMAGE_FORMAT_RGB => {
                    if raw.len() < px_count * 3 {
                        return None;
                    }
                    let mut out = Vec::with_capacity(px_count * 4);
                    for chunk in raw[..px_count * 3].chunks_exact(3) {
                        out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
                    }
                    out
                }
                ffi::GHOSTTY_KITTY_IMAGE_FORMAT_GRAY_ALPHA => {
                    if raw.len() < px_count * 2 {
                        return None;
                    }
                    let mut out = Vec::with_capacity(px_count * 4);
                    for chunk in raw[..px_count * 2].chunks_exact(2) {
                        out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
                    }
                    out
                }
                ffi::GHOSTTY_KITTY_IMAGE_FORMAT_GRAY => {
                    if raw.len() < px_count {
                        return None;
                    }
                    let mut out = Vec::with_capacity(px_count * 4);
                    for &g in &raw[..px_count] {
                        out.extend_from_slice(&[g, g, g, 255]);
                    }
                    out
                }
                _ => return None,
            };
            Some((width, height, generation, rgba))
        }

        pub fn snapshot(&mut self) -> Snapshot {
            unsafe {
                let _ = ffi::ghostty_render_state_update(self.render_state, self.raw);
            }
            let mut cols = 0u16;
            let mut rows = 0u16;
            let mut cursor_visible = false;
            let mut cursor_blinking = false;
            let mut cursor_style: c_int = ffi::GHOSTTY_TERMINAL_CURSOR_STYLE_BLOCK;
            let mut cursor_has_vp = false;
            let mut cursor_x = 0u16;
            let mut cursor_y = 0u16;
            unsafe {
                let _ = ffi::ghostty_render_state_get(self.render_state, ffi::GHOSTTY_RENDER_STATE_DATA_COLS, (&mut cols as *mut u16).cast());
                let _ = ffi::ghostty_render_state_get(self.render_state, ffi::GHOSTTY_RENDER_STATE_DATA_ROWS, (&mut rows as *mut u16).cast());
                let _ = ffi::ghostty_render_state_get(self.render_state, ffi::GHOSTTY_RENDER_STATE_DATA_CURSOR_VISIBLE, (&mut cursor_visible as *mut bool).cast());
                let _ = ffi::ghostty_render_state_get(self.render_state, ffi::GHOSTTY_RENDER_STATE_DATA_CURSOR_BLINKING, (&mut cursor_blinking as *mut bool).cast());
                let _ = ffi::ghostty_render_state_get(self.render_state, ffi::GHOSTTY_RENDER_STATE_DATA_CURSOR_VISUAL_STYLE, (&mut cursor_style as *mut c_int).cast());
                let _ = ffi::ghostty_render_state_get(self.render_state, ffi::GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_HAS_VALUE, (&mut cursor_has_vp as *mut bool).cast());
                let _ = ffi::ghostty_render_state_get(self.render_state, ffi::GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_X, (&mut cursor_x as *mut u16).cast());
                let _ = ffi::ghostty_render_state_get(self.render_state, ffi::GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_Y, (&mut cursor_y as *mut u16).cast());
            }

            let cursor = CursorInfo {
                row: cursor_y,
                col: cursor_x,
                visible: cursor_visible && cursor_has_vp,
                style: match cursor_style {
                    ffi::GHOSTTY_TERMINAL_CURSOR_STYLE_BAR => CursorStyle::Bar,
                    ffi::GHOSTTY_TERMINAL_CURSOR_STYLE_UNDERLINE => CursorStyle::Underline,
                    ffi::GHOSTTY_TERMINAL_CURSOR_STYLE_BLOCK_HOLLOW => CursorStyle::Hollow,
                    _ => CursorStyle::Block,
                },
                blinking: cursor_blinking,
            };

            let mut lines = Vec::with_capacity(rows as usize);
            let mut row_iter = self.row_iter;
            let iter_ok = unsafe {
                ffi::ghostty_render_state_get(
                    self.render_state,
                    ffi::GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
                    (&mut row_iter as *mut ffi::GhosttyRenderStateRowIterator).cast(),
                ) == ffi::GHOSTTY_SUCCESS
            };
            if iter_ok {
                let mut utf8_stack = [0u8; 64];
                while unsafe { ffi::ghostty_render_state_row_iterator_next(self.row_iter) } {
                    let mut raw_row: ffi::GhosttyRow = 0;
                    let mut wrapped = false;
                    unsafe {
                        if ffi::ghostty_render_state_row_get(
                            self.row_iter,
                            ffi::GHOSTTY_RENDER_STATE_ROW_DATA_RAW,
                            (&mut raw_row as *mut ffi::GhosttyRow).cast(),
                        ) == ffi::GHOSTTY_SUCCESS
                        {
                            let _ = ffi::ghostty_row_get(
                                raw_row,
                                ffi::GHOSTTY_ROW_DATA_WRAP,
                                (&mut wrapped as *mut bool).cast(),
                            );
                        }
                    }

                    let mut row_cells = self.row_cells;
                    let mut cells = Vec::with_capacity(cols as usize);
                    let cells_ok = unsafe {
                        ffi::ghostty_render_state_row_get(
                            self.row_iter,
                            ffi::GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
                            (&mut row_cells as *mut ffi::GhosttyRenderStateRowCells).cast(),
                        ) == ffi::GHOSTTY_SUCCESS
                    };
                    if cells_ok {
                        while unsafe { ffi::ghostty_render_state_row_cells_next(self.row_cells) } {
                            let mut raw_cell: ffi::GhosttyCell = 0;
                            let mut wide_raw: c_int = ffi::GHOSTTY_CELL_WIDE_NARROW;
                            let mut has_hyperlink = false;
                            let mut has_styling = false;
                            unsafe {
                                if ffi::ghostty_render_state_row_cells_get(
                                    self.row_cells,
                                    ffi::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW,
                                    (&mut raw_cell as *mut ffi::GhosttyCell).cast(),
                                ) == ffi::GHOSTTY_SUCCESS
                                {
                                    let _ = ffi::ghostty_cell_get(
                                        raw_cell,
                                        ffi::GHOSTTY_CELL_DATA_WIDE,
                                        (&mut wide_raw as *mut c_int).cast(),
                                    );
                                    let _ = ffi::ghostty_cell_get(
                                        raw_cell,
                                        ffi::GHOSTTY_CELL_DATA_HAS_HYPERLINK,
                                        (&mut has_hyperlink as *mut bool).cast(),
                                    );
                                }
                                let _ = ffi::ghostty_render_state_row_cells_get(
                                    self.row_cells,
                                    ffi::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_HAS_STYLING,
                                    (&mut has_styling as *mut bool).cast(),
                                );
                            }

                            let mut fg = None;
                            let mut bg = None;
                            let mut bold = false;
                            let mut dim = false;
                            let mut italic = false;
                            let mut underline = false;
                            let mut inverse = false;
                            let mut invisible = false;
                            let mut strikethrough = false;

                            let mut fg_rgb = ffi::GhosttyColorRgb::default();
                            if unsafe {
                                ffi::ghostty_render_state_row_cells_get(
                                    self.row_cells,
                                    ffi::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR,
                                    (&mut fg_rgb as *mut ffi::GhosttyColorRgb).cast(),
                                )
                            } == ffi::GHOSTTY_SUCCESS
                            {
                                fg = Some([fg_rgb.r, fg_rgb.g, fg_rgb.b]);
                            }

                            let mut bg_rgb = ffi::GhosttyColorRgb::default();
                            if unsafe {
                                ffi::ghostty_render_state_row_cells_get(
                                    self.row_cells,
                                    ffi::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR,
                                    (&mut bg_rgb as *mut ffi::GhosttyColorRgb).cast(),
                                )
                            } == ffi::GHOSTTY_SUCCESS
                            {
                                bg = Some([bg_rgb.r, bg_rgb.g, bg_rgb.b]);
                            }

                            if has_styling {
                                let mut style: ffi::GhosttyStyle = unsafe { std::mem::zeroed() };
                                style.size = std::mem::size_of::<ffi::GhosttyStyle>();
                                if unsafe {
                                    ffi::ghostty_render_state_row_cells_get(
                                        self.row_cells,
                                        ffi::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE,
                                        (&mut style as *mut ffi::GhosttyStyle).cast(),
                                    )
                                } == ffi::GHOSTTY_SUCCESS
                                {
                                    bold = style.bold;
                                    dim = style.faint;
                                    italic = style.italic;
                                    underline = style.underline != 0;
                                    inverse = style.inverse;
                                    invisible = style.invisible;
                                    strikethrough = style.strikethrough;
                                }
                            }

                            let mut gbuf = ffi::GhosttyBuffer {
                                ptr: utf8_stack.as_mut_ptr(),
                                cap: utf8_stack.len(),
                                len: 0,
                            };
                            let gr = unsafe {
                                ffi::ghostty_render_state_row_cells_get(
                                    self.row_cells,
                                    ffi::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8,
                                    (&mut gbuf as *mut ffi::GhosttyBuffer).cast(),
                                )
                            };
                            let text = if gr == ffi::GHOSTTY_SUCCESS {
                                if gbuf.len == 0 {
                                    String::new()
                                } else {
                                    String::from_utf8_lossy(&utf8_stack[..gbuf.len]).into_owned()
                                }
                            } else if gr == ffi::GHOSTTY_OUT_OF_SPACE && gbuf.len > 0 && gbuf.len <= 1024 {
                                let mut dyn_buf = vec![0u8; gbuf.len];
                                let mut gbuf2 = ffi::GhosttyBuffer {
                                    ptr: dyn_buf.as_mut_ptr(),
                                    cap: dyn_buf.len(),
                                    len: 0,
                                };
                                if unsafe {
                                    ffi::ghostty_render_state_row_cells_get(
                                        self.row_cells,
                                        ffi::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8,
                                        (&mut gbuf2 as *mut ffi::GhosttyBuffer).cast(),
                                    )
                                } == ffi::GHOSTTY_SUCCESS
                                {
                                    String::from_utf8_lossy(&dyn_buf[..gbuf2.len]).into_owned()
                                } else {
                                    String::new()
                                }
                            } else {
                                String::new()
                            };

                            let wide = match wide_raw {
                                ffi::GHOSTTY_CELL_WIDE_WIDE => CellWide::Wide,
                                ffi::GHOSTTY_CELL_WIDE_SPACER_TAIL => CellWide::SpacerTail,
                                ffi::GHOSTTY_CELL_WIDE_SPACER_HEAD => CellWide::SpacerHead,
                                _ => CellWide::Narrow,
                            };

                            cells.push(Cell {
                                text,
                                fg,
                                bg,
                                bold,
                                dim,
                                italic,
                                underline,
                                inverse,
                                invisible,
                                strikethrough,
                                wide,
                                has_hyperlink,
                            });
                        }
                    }
                    lines.push(Row { cells, wrapped });
                }
            }

            let (kitty_generation, placements) = self.collect_placements();
            Snapshot {
                rows,
                cols,
                lines,
                cursor,
                kitty_generation,
                placements,
            }
        }

        fn collect_placements(&mut self) -> (u64, Vec<ImagePlacement>) {
            if !self.kitty_enabled {
                return (0, Vec::new());
            }
            let mut graphics: ffi::GhosttyKittyGraphics = std::ptr::null_mut();
            let r = unsafe {
                ffi::ghostty_terminal_get(
                    self.raw,
                    ffi::GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS,
                    (&mut graphics as *mut ffi::GhosttyKittyGraphics).cast(),
                )
            };
            if r != ffi::GHOSTTY_SUCCESS || graphics.is_null() {
                return (0, Vec::new());
            }
            let mut kitty_generation = 0u64;
            unsafe {
                let _ = ffi::ghostty_kitty_graphics_get(
                    graphics,
                    ffi::GHOSTTY_KITTY_GRAPHICS_DATA_GENERATION,
                    (&mut kitty_generation as *mut u64).cast(),
                );
            }
            let mut piter = self.placement_iter;
            let iter_r = unsafe {
                ffi::ghostty_kitty_graphics_get(
                    graphics,
                    ffi::GHOSTTY_KITTY_GRAPHICS_DATA_PLACEMENT_ITERATOR,
                    (&mut piter as *mut ffi::GhosttyKittyGraphicsPlacementIterator).cast(),
                )
            };
            if iter_r != ffi::GHOSTTY_SUCCESS {
                return (kitty_generation, Vec::new());
            }
            let layer = ffi::GHOSTTY_KITTY_PLACEMENT_LAYER_ALL;
            unsafe {
                let _ = ffi::ghostty_kitty_graphics_placement_iterator_set(
                    self.placement_iter,
                    ffi::GHOSTTY_KITTY_GRAPHICS_PLACEMENT_ITERATOR_OPTION_LAYER,
                    (&layer as *const c_int).cast(),
                );
            }
            let mut placements = Vec::new();
            while unsafe { ffi::ghostty_kitty_graphics_placement_next(self.placement_iter) } {
                let mut is_virtual = false;
                let mut image_id = 0u32;
                let mut placement_id = 0u32;
                let mut x_offset = 0u32;
                let mut y_offset = 0u32;
                let mut z_index = 0i32;
                unsafe {
                    let _ = ffi::ghostty_kitty_graphics_placement_get(self.placement_iter, ffi::GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_IS_VIRTUAL, (&mut is_virtual as *mut bool).cast());
                    if is_virtual {
                        continue;
                    }
                    let _ = ffi::ghostty_kitty_graphics_placement_get(self.placement_iter, ffi::GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_IMAGE_ID, (&mut image_id as *mut u32).cast());
                    let _ = ffi::ghostty_kitty_graphics_placement_get(self.placement_iter, ffi::GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_PLACEMENT_ID, (&mut placement_id as *mut u32).cast());
                    let _ = ffi::ghostty_kitty_graphics_placement_get(self.placement_iter, ffi::GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_X_OFFSET, (&mut x_offset as *mut u32).cast());
                    let _ = ffi::ghostty_kitty_graphics_placement_get(self.placement_iter, ffi::GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_Y_OFFSET, (&mut y_offset as *mut u32).cast());
                    let _ = ffi::ghostty_kitty_graphics_placement_get(self.placement_iter, ffi::GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_Z, (&mut z_index as *mut i32).cast());
                }
                let img = unsafe { ffi::ghostty_kitty_graphics_image(graphics, image_id) };
                if img.is_null() {
                    continue;
                }
                let mut info = ffi::GhosttyKittyGraphicsPlacementRenderInfo {
                    size: std::mem::size_of::<ffi::GhosttyKittyGraphicsPlacementRenderInfo>(),
                    pixel_width: 0,
                    pixel_height: 0,
                    grid_cols: 0,
                    grid_rows: 0,
                    viewport_col: 0,
                    viewport_row: 0,
                    viewport_visible: false,
                    source_x: 0,
                    source_y: 0,
                    source_width: 0,
                    source_height: 0,
                };
                if unsafe {
                    ffi::ghostty_kitty_graphics_placement_render_info(
                        self.placement_iter,
                        img,
                        self.raw,
                        &mut info,
                    )
                } != ffi::GHOSTTY_SUCCESS
                    || !info.viewport_visible
                {
                    continue;
                }
                let mut img_w = 0u32;
                let mut img_h = 0u32;
                let mut img_fmt: c_int = 0;
                let mut img_gen = 0u64;
                unsafe {
                    let _ = ffi::ghostty_kitty_graphics_image_get(img, ffi::GHOSTTY_KITTY_IMAGE_DATA_WIDTH, (&mut img_w as *mut u32).cast());
                    let _ = ffi::ghostty_kitty_graphics_image_get(img, ffi::GHOSTTY_KITTY_IMAGE_DATA_HEIGHT, (&mut img_h as *mut u32).cast());
                    let _ = ffi::ghostty_kitty_graphics_image_get(img, ffi::GHOSTTY_KITTY_IMAGE_DATA_FORMAT, (&mut img_fmt as *mut c_int).cast());
                    let _ = ffi::ghostty_kitty_graphics_image_get(img, ffi::GHOSTTY_KITTY_IMAGE_DATA_GENERATION, (&mut img_gen as *mut u64).cast());
                }
                let format = match img_fmt {
                    ffi::GHOSTTY_KITTY_IMAGE_FORMAT_RGB => ImageFormat::Rgb,
                    ffi::GHOSTTY_KITTY_IMAGE_FORMAT_RGBA => ImageFormat::Rgba,
                    ffi::GHOSTTY_KITTY_IMAGE_FORMAT_GRAY_ALPHA => ImageFormat::GrayAlpha,
                    ffi::GHOSTTY_KITTY_IMAGE_FORMAT_GRAY => ImageFormat::Gray,
                    _ => continue,
                };
                placements.push(ImagePlacement {
                    image_id,
                    placement_id,
                    generation: img_gen,
                    z_index,
                    viewport_col: info.viewport_col,
                    viewport_row: info.viewport_row,
                    x_offset,
                    y_offset,
                    pixel_width: info.pixel_width,
                    pixel_height: info.pixel_height,
                    grid_cols: info.grid_cols,
                    grid_rows: info.grid_rows,
                    source_x: info.source_x,
                    source_y: info.source_y,
                    source_width: info.source_width,
                    source_height: info.source_height,
                    image_width: img_w,
                    image_height: img_h,
                    format,
                });
            }
            placements.sort_by_key(|p| (p.z_index, p.image_id, p.placement_id));
            (kitty_generation, placements)
        }

        pub fn encode_key(&mut self, input: KeyInput<'_>) -> Option<Vec<u8>> {
            let key = match input.code {
                KeyCode::Up => ffi::GHOSTTY_KEY_ARROW_UP,
                KeyCode::Down => ffi::GHOSTTY_KEY_ARROW_DOWN,
                KeyCode::Left => ffi::GHOSTTY_KEY_ARROW_LEFT,
                KeyCode::Right => ffi::GHOSTTY_KEY_ARROW_RIGHT,
                KeyCode::Home => ffi::GHOSTTY_KEY_HOME,
                KeyCode::End => ffi::GHOSTTY_KEY_END,
                KeyCode::Insert => ffi::GHOSTTY_KEY_INSERT,
                KeyCode::Delete => ffi::GHOSTTY_KEY_DELETE,
                KeyCode::PageUp => ffi::GHOSTTY_KEY_PAGE_UP,
                KeyCode::PageDown => ffi::GHOSTTY_KEY_PAGE_DOWN,
                KeyCode::Enter => ffi::GHOSTTY_KEY_ENTER,
                KeyCode::Tab => ffi::GHOSTTY_KEY_TAB,
                KeyCode::Backspace => ffi::GHOSTTY_KEY_BACKSPACE,
                KeyCode::Escape => ffi::GHOSTTY_KEY_ESCAPE,
                KeyCode::Space => ffi::GHOSTTY_KEY_SPACE,
                KeyCode::Function(n @ 1..=12) => ffi::GHOSTTY_KEY_F1 + c_int::from(n - 1),
                KeyCode::AsciiLetter(b) if b.is_ascii_alphabetic() => {
                    ffi::GHOSTTY_KEY_A + c_int::from(b.to_ascii_lowercase() - b'a')
                }
                _ => ffi::GHOSTTY_KEY_UNIDENTIFIED,
            };
            let mods = encode_mods(input.mods);
            unsafe {
                ffi::ghostty_key_encoder_setopt_from_terminal(self.key_encoder, self.raw);
                ffi::ghostty_key_event_set_action(self.key_event, ffi::GHOSTTY_KEY_ACTION_PRESS);
                ffi::ghostty_key_event_set_key(self.key_event, key);
                ffi::ghostty_key_event_set_mods(self.key_event, mods);
                ffi::ghostty_key_event_set_consumed_mods(self.key_event, 0);
                ffi::ghostty_key_event_set_composing(self.key_event, false);
                ffi::ghostty_key_event_set_unshifted_codepoint(
                    self.key_event,
                    input.unshifted.map_or(0, u32::from),
                );
                if let Some(text) = input.utf8.filter(|s| !s.is_empty()) {
                    ffi::ghostty_key_event_set_utf8(
                        self.key_event,
                        text.as_ptr().cast::<c_char>(),
                        text.len(),
                    );
                } else {
                    ffi::ghostty_key_event_set_utf8(self.key_event, std::ptr::null(), 0);
                }

                let mut buf = [0u8; 128];
                let mut written = 0usize;
                let r = ffi::ghostty_key_encoder_encode(
                    self.key_encoder,
                    self.key_event,
                    buf.as_mut_ptr().cast::<c_char>(),
                    buf.len(),
                    &mut written,
                );
                if r == ffi::GHOSTTY_SUCCESS && written > 0 {
                    return Some(buf[..written].to_vec());
                }
                if r == ffi::GHOSTTY_OUT_OF_SPACE && written > 0 && written <= 4096 {
                    let mut dyn_buf = vec![0u8; written];
                    let mut w2 = 0usize;
                    if ffi::ghostty_key_encoder_encode(
                        self.key_encoder,
                        self.key_event,
                        dyn_buf.as_mut_ptr().cast::<c_char>(),
                        dyn_buf.len(),
                        &mut w2,
                    ) == ffi::GHOSTTY_SUCCESS
                        && w2 > 0
                    {
                        dyn_buf.truncate(w2);
                        return Some(dyn_buf);
                    }
                }
            }
            None
        }

        pub fn encode_mouse(&mut self, input: MouseInput) -> Option<Vec<u8>> {
            let size = ffi::GhosttyMouseEncoderSize {
                size: std::mem::size_of::<ffi::GhosttyMouseEncoderSize>(),
                screen_width: u32::from(self.callbacks.cols) * self.callbacks.cell_w_px.max(1),
                screen_height: u32::from(self.callbacks.rows) * self.callbacks.cell_h_px.max(1),
                cell_width: self.callbacks.cell_w_px.max(1),
                cell_height: self.callbacks.cell_h_px.max(1),
                padding_top: 0,
                padding_bottom: 0,
                padding_right: 0,
                padding_left: 0,
            };
            let action = match input.action {
                MouseAction::Press => ffi::GHOSTTY_MOUSE_ACTION_PRESS,
                MouseAction::Release => ffi::GHOSTTY_MOUSE_ACTION_RELEASE,
                MouseAction::Motion => ffi::GHOSTTY_MOUSE_ACTION_MOTION,
            };
            let track = true;
            unsafe {
                ffi::ghostty_mouse_encoder_setopt_from_terminal(self.mouse_encoder, self.raw);
                ffi::ghostty_mouse_encoder_setopt(
                    self.mouse_encoder,
                    ffi::GHOSTTY_MOUSE_ENCODER_OPT_SIZE,
                    (&size as *const ffi::GhosttyMouseEncoderSize).cast(),
                );
                ffi::ghostty_mouse_encoder_setopt(
                    self.mouse_encoder,
                    ffi::GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED,
                    (&input.any_button_pressed as *const bool).cast(),
                );
                ffi::ghostty_mouse_encoder_setopt(
                    self.mouse_encoder,
                    ffi::GHOSTTY_MOUSE_ENCODER_OPT_TRACK_LAST_CELL,
                    (&track as *const bool).cast(),
                );
                ffi::ghostty_mouse_event_set_action(self.mouse_event, action);
                match input.button {
                    Some(MouseButton::Left) => {
                        ffi::ghostty_mouse_event_set_button(self.mouse_event, ffi::GHOSTTY_MOUSE_BUTTON_LEFT)
                    }
                    Some(MouseButton::Right) => {
                        ffi::ghostty_mouse_event_set_button(self.mouse_event, ffi::GHOSTTY_MOUSE_BUTTON_RIGHT)
                    }
                    Some(MouseButton::Middle) => {
                        ffi::ghostty_mouse_event_set_button(self.mouse_event, ffi::GHOSTTY_MOUSE_BUTTON_MIDDLE)
                    }
                    Some(MouseButton::WheelUp) => {
                        ffi::ghostty_mouse_event_set_button(self.mouse_event, ffi::GHOSTTY_MOUSE_BUTTON_FOUR)
                    }
                    Some(MouseButton::WheelDown) => {
                        ffi::ghostty_mouse_event_set_button(self.mouse_event, ffi::GHOSTTY_MOUSE_BUTTON_FIVE)
                    }
                    None => ffi::ghostty_mouse_event_clear_button(self.mouse_event),
                }
                ffi::ghostty_mouse_event_set_mods(self.mouse_event, encode_mods(input.mods));
                ffi::ghostty_mouse_event_set_position(
                    self.mouse_event,
                    ffi::GhosttyMousePosition {
                        x: input.x_px.max(0.),
                        y: input.y_px.max(0.),
                    },
                );

                let mut buf = [0u8; 64];
                let mut written = 0usize;
                let r = ffi::ghostty_mouse_encoder_encode(
                    self.mouse_encoder,
                    self.mouse_event,
                    buf.as_mut_ptr().cast::<c_char>(),
                    buf.len(),
                    &mut written,
                );
                if r == ffi::GHOSTTY_SUCCESS && written > 0 {
                    return Some(buf[..written].to_vec());
                }
            }
            None
        }
    }

    fn encode_mods(m: Modifiers) -> ffi::GhosttyMods {
        let mut bits = 0;
        if m.shift {
            bits |= ffi::GHOSTTY_MODS_SHIFT;
        }
        if m.ctrl {
            bits |= ffi::GHOSTTY_MODS_CTRL;
        }
        if m.alt {
            bits |= ffi::GHOSTTY_MODS_ALT;
        }
        if m.super_key {
            bits |= ffi::GHOSTTY_MODS_SUPER;
        }
        bits
    }
}

#[cfg(not(has_ghostty_vt))]
mod imp {
    use super::*;

    pub fn install_png_decoder(_decoder: PngDecoder) {}
    pub fn version() -> Option<String> {
        None
    }
    pub fn kitty_graphics_supported() -> bool {
        false
    }

    pub struct Terminal;

    impl Terminal {
        pub fn new(
            _cols: u16,
            _rows: u16,
            _cell_w_px: u32,
            _cell_h_px: u32,
            _scrollback_bytes: usize,
        ) -> Result<Self, String> {
            Err("libghostty-vt was not linked into this build".into())
        }
        pub fn set_colors(
            &mut self,
            _fg: [u8; 3],
            _bg: [u8; 3],
            _cursor: Option<[u8; 3]>,
            _palette_16: Option<&[[u8; 3]; 16]>,
            _dark: bool,
        ) {
        }
        pub fn set_cursor_style(&mut self, _style: CursorStyle, _blink: Option<bool>) {}
        pub fn set_kitty_image_limit(&mut self, _bytes: u64) {}
        pub fn feed(&mut self, _data: &[u8]) {}
        pub fn take_pty_writes(&mut self) -> Vec<u8> {
            Vec::new()
        }
        pub fn clear_pty_writes(&mut self) {}
        pub fn resize(&mut self, _cols: u16, _rows: u16, _cell_w_px: u32, _cell_h_px: u32) {}
        pub fn size(&self) -> (u16, u16) {
            (24, 80)
        }
        pub fn scroll_delta(&mut self, _delta: isize) {}
        pub fn scroll_bottom(&mut self) {}
        pub fn scrollbar(&self) -> Scrollbar {
            Scrollbar::default()
        }
        pub fn alternate_screen(&self) -> bool {
            false
        }
        pub fn mode(&self, _value: u16, _ansi: bool) -> bool {
            false
        }
        pub fn bracketed_paste(&self) -> bool {
            false
        }
        pub fn application_cursor(&self) -> bool {
            false
        }
        pub fn mouse_tracking(&self) -> bool {
            false
        }
        pub fn kitty_keyboard_flags(&self) -> u8 {
            0
        }
        pub fn title(&self) -> Option<String> {
            None
        }
        pub fn hyperlink_at(&self, _row: u16, _col: u16) -> Option<String> {
            None
        }
        pub fn image_rgba(&self, _image_id: u32) -> Option<(u32, u32, u64, Vec<u8>)> {
            None
        }
        pub fn snapshot(&mut self) -> Snapshot {
            Snapshot::default()
        }
        pub fn encode_key(&mut self, _input: KeyInput<'_>) -> Option<Vec<u8>> {
            None
        }
        pub fn encode_mouse(&mut self, _input: MouseInput) -> Option<Vec<u8>> {
            None
        }
    }
}

pub use imp::{Terminal, install_png_decoder, kitty_graphics_supported, version};

#[cfg(all(test, has_ghostty_vt))]
mod tests {
    use super::*;

    #[test]
    fn renders_ansi_wide_chars_reflow_hyperlinks_and_queries() {
        let mut t = Terminal::new(20, 4, 8, 16, 1024 * 1024).unwrap();
        assert!(version().is_some());
        t.set_colors([0xe8, 0xe6, 0xe3], [0x1c, 0x21, 0x28], Some([0x7e, 0xc8, 0xc8]), None, true);
        t.feed("a\x1b[41m界\x1b[0mb ".as_bytes());
        t.feed(b"\x1b]8;;https://example.org/docs\x1b\\docs\x1b]8;;\x1b\\");
        let snap = t.snapshot();
        assert_eq!((snap.rows, snap.cols), (4, 20));
        assert_eq!(snap.lines[0].cells[0].text, "a");
        assert_eq!(snap.lines[0].cells[1].text, "界");
        assert_eq!(snap.lines[0].cells[1].wide, CellWide::Wide);
        assert_eq!(snap.lines[0].cells[2].wide, CellWide::SpacerTail);
        assert_eq!(snap.lines[0].cells[3].text, "b");
        assert_eq!(
            t.hyperlink_at(0, 6).as_deref(),
            Some("https://example.org/docs")
        );
        assert_eq!(t.hyperlink_at(0, 0), None);

        // Device queries (DA1, DSR, XTWINOPS, color scheme) emit PTY replies,
        // while OSC 52 clipboard must NOT emit any reply or touch clipboard.
        t.clear_pty_writes();
        t.feed(b"\x1b[c\x1b[6n\x1b[14t\x1b[?996n\x1b]52;c;?\x07");
        let replies = String::from_utf8_lossy(&t.take_pty_writes()).into_owned();
        assert!(replies.contains("\x1b[?62;"), "missing DA1: {replies:?}");
        assert!(replies.contains("R"), "missing CPR: {replies:?}");
        assert!(replies.contains("\x1b[4;64;160t"), "missing XTWINOPS 14t: {replies:?}");
        assert!(replies.contains("\x1b[?997;1n"), "missing dark scheme reply: {replies:?}");
        assert!(!replies.contains("]52;"), "OSC 52 leaked: {replies:?}");
    }

    #[test]
    fn kitty_graphics_stores_rgba_image_and_reports_placement() {
        if !kitty_graphics_supported() {
            return;
        }
        let mut t = Terminal::new(20, 6, 8, 16, 1024 * 1024).unwrap();
        // Transmit 1x1 red RGBA pixel (ff 00 00 ff -> base64 "/wAA/w=="), display with id=7
        t.feed(b"\x1b_Ga=T,f=32,s=1,v=1,i=7,c=2,r=1;/wAA/w==\x1b\\");
        let snap = t.snapshot();
        assert_eq!(snap.placements.len(), 1);
        let p = &snap.placements[0];
        assert_eq!(p.image_id, 7);
        assert_eq!((p.grid_cols, p.grid_rows), (2, 1));
        assert_eq!((p.viewport_col, p.viewport_row), (0, 0));
        let (w, h, _gen, rgba) = t.image_rgba(7).unwrap();
        assert_eq!((w, h), (1, 1));
        assert_eq!(rgba, vec![255, 0, 0, 255]);
    }

    #[test]
    fn parses_ghostty_colors_and_palette_entries() {
        assert_eq!(parse_color("1c2128"), Some([0x1c, 0x21, 0x28]));
        assert_eq!(parse_color("#7ec8c8"), Some([0x7e, 0xc8, 0xc8]));
        assert_eq!(parse_palette_entry("0=22272e"), Some((0, [0x22, 0x27, 0x2e])));
        assert_eq!(parse_palette_entry("15=#f3f5f7"), Some((15, [0xf3, 0xf5, 0xf7])));
    }
}
