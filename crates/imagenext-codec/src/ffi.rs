//! Declarations of the C shims in `csrc/`.

use std::ffi::{c_char, c_int, c_void, CStr};

extern "C" {
    pub fn inx_webp_encode(
        pixels: *const u8,
        width: c_int,
        height: c_int,
        stride: c_int,
        channels: c_int,
        lossless: c_int,
        quality: f32,
        thread_level: c_int,
        icc: *const u8,
        icc_size: usize,
        out: *mut *mut u8,
        out_size: *mut usize,
        err: *mut c_char,
        err_size: usize,
    ) -> c_int;

    pub fn inx_anim_new(
        width: c_int,
        height: c_int,
        bgcolor: u32,
        thread_level: c_int,
        err: *mut c_char,
        err_size: usize,
    ) -> *mut c_void;

    pub fn inx_anim_add(
        handle: *mut c_void,
        argb: *const u32,
        timestamp_ms: c_int,
        err: *mut c_char,
        err_size: usize,
    ) -> c_int;

    pub fn inx_anim_finish(
        handle: *mut c_void,
        end_timestamp_ms: c_int,
        set_loop: c_int,
        loop_count: c_int,
        icc: *const u8,
        icc_size: usize,
        out: *mut *mut u8,
        out_size: *mut usize,
        err: *mut c_char,
        err_size: usize,
    ) -> c_int;

    pub fn inx_anim_free(handle: *mut c_void);

    pub fn inx_avif_encode(
        pixels: *const u8,
        width: c_int,
        height: c_int,
        stride: c_int,
        channels: c_int,
        src_depth: c_int,
        quality: c_int,
        speed: c_int,
        yuv420: c_int,
        depth: c_int,
        cp: c_int,
        tc: c_int,
        mc: c_int,
        auto_tiling: c_int,
        tile_rows_log2: c_int,
        tile_cols_log2: c_int,
        jobs: c_int,
        icc: *const u8,
        icc_size: usize,
        out: *mut *mut u8,
        out_size: *mut usize,
        err: *mut c_char,
        err_size: usize,
    ) -> c_int;

    pub fn inx_webp_decode_rgba(
        data: *const u8,
        size: usize,
        width: *mut c_int,
        height: *mut c_int,
        out: *mut *mut u8,
    ) -> c_int;

    pub fn inx_webp_free_decoded(p: *mut u8);

    pub fn inx_webp_anim_decode(
        data: *const u8,
        size: usize,
        width: *mut c_int,
        height: *mut c_int,
        frame_count: *mut c_int,
        loop_count: *mut c_int,
        out: *mut *mut u8,
        timestamps: *mut *mut c_int,
    ) -> c_int;

    pub fn inx_avif_decode_rgba(
        data: *const u8,
        size: usize,
        width: *mut c_int,
        height: *mut c_int,
        out: *mut *mut u8,
        err: *mut c_char,
        err_size: usize,
    ) -> c_int;

    pub fn inx_free(p: *mut u8);
}

/// Error message buffer handed to the shims.
pub struct ErrBuf([c_char; 256]);

impl ErrBuf {
    pub fn new() -> Self {
        ErrBuf([0; 256])
    }
    pub fn ptr(&mut self) -> *mut c_char {
        self.0.as_mut_ptr()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn message(&self) -> String {
        // SAFETY: the shims always write a NUL-terminated string (snprintf) or
        // leave the zero-initialized buffer untouched.
        unsafe { CStr::from_ptr(self.0.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    }
}

/// Moves a malloc'd buffer returned by a shim into a `Vec` and frees it.
///
/// # Safety
/// `ptr` must come from a shim (malloc) and hold at least `size` bytes.
pub unsafe fn take_buffer(ptr: *mut u8, size: usize) -> Vec<u8> {
    let v = std::slice::from_raw_parts(ptr, size).to_vec();
    inx_free(ptr);
    v
}
