#![expect(unsafe_code, reason = "the C ABI is raw pointers and exported symbols")]
#![allow(non_camel_case_types)]

use std::alloc::{Layout, alloc, dealloc};
use std::ffi::c_char;
use std::panic::catch_unwind;
use std::ptr;

use shapeof_core::{MAX_INPUT_UTF16, Outcome, Target};

pub const SHAPEOF_OK: u32 = 0;
pub const SHAPEOF_INVALID_UTF8: u32 = 1;
pub const SHAPEOF_INVALID_ARGUMENT: u32 = 2;
pub const SHAPEOF_INTERNAL: u32 = 3;

pub const SHAPEOF_OPENAI: u32 = 0;
pub const SHAPEOF_ANTHROPIC: u32 = 1;
pub const SHAPEOF_PLAIN: u32 = 2;

pub const SHAPEOF_MAX_INPUT_UTF16: usize = 1_000_000;
const _: () = assert!(SHAPEOF_MAX_INPUT_UTF16 == MAX_INPUT_UTF16);

#[repr(C)]
#[derive(Debug)]
pub struct shapeof_report {
    pub status: u32,
    pub data: *mut u8,
    pub len: usize,
}

#[cfg(all(target_arch = "wasm32", target_pointer_width = "32"))]
const _: () = {
    assert!(size_of::<shapeof_report>() == 12);
    assert!(align_of::<shapeof_report>() == 4);
    assert!(std::mem::offset_of!(shapeof_report, status) == 0);
    assert!(std::mem::offset_of!(shapeof_report, data) == 4);
    assert!(std::mem::offset_of!(shapeof_report, len) == 8);
};

/// # Safety
/// A non-null `input` points to `len` readable bytes for this call.
unsafe fn input_report(input: *const u8, len: usize, target: u32) -> Result<String, u32> {
    let target = match target {
        SHAPEOF_OPENAI => Target::OpenAi,
        SHAPEOF_ANTHROPIC => Target::Anthropic,
        SHAPEOF_PLAIN => Target::Plain,
        _ => return Err(SHAPEOF_INVALID_ARGUMENT),
    };
    if len != 0 && input.is_null() {
        return Err(SHAPEOF_INVALID_ARGUMENT);
    }
    if len > 3 * MAX_INPUT_UTF16 {
        return Ok(Outcome::TooLarge.report());
    }
    let bytes = if len == 0 {
        &[]
    } else {
        // SAFETY: the non-null input is readable for this bounded length.
        unsafe { std::slice::from_raw_parts(input, len) }
    };
    let text = std::str::from_utf8(bytes).map_err(|_| SHAPEOF_INVALID_UTF8)?;

    Ok(shapeof_core::report(text, target))
}

/// The input is borrowed for this call. Null input requires zero length.
/// With valid arguments, a length exceeding three bytes per permitted UTF-16
/// unit yields a `too_large` report before the UTF-8 encoding is checked.
/// A null output is ignored. On return, release the report with
/// `shapeof_report_free`, including before reusing the output for another call.
///
/// # Safety
/// A non-null input must be readable for `input_len` bytes for this call.
/// A non-null `out` must point to a writable, aligned `shapeof_report`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shapeof_infer(input: *const u8, input_len: usize, target: u32, out: *mut shapeof_report) {
    if out.is_null() {
        return;
    }
    let mut result = shapeof_report { status: SHAPEOF_OK, data: ptr::null_mut(), len: 0 };
    // SAFETY: the input is borrowed under the caller's contract for this call only.
    match catch_unwind(|| unsafe { input_report(input, input_len, target) }) {
        Ok(Ok(report)) => {
            let report = report.into_bytes().into_boxed_slice();
            result.len = report.len();
            result.data = Box::into_raw(report).cast::<u8>();
        }
        Ok(Err(status)) => result.status = status,
        Err(_) => result.status = SHAPEOF_INTERNAL,
    }

    // SAFETY: the caller passes a writable `shapeof_report`.
    unsafe { out.write(result) };
}

/// # Safety
/// `report` is null or points to the writable report initialized by
/// `shapeof_infer`. Its data and length must be unmodified. Releasing the
/// same struct again is harmless. A copy must not be released separately.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shapeof_report_free(report: *mut shapeof_report) {
    // SAFETY: the caller passes null or a valid `shapeof_report`.
    let Some(report) = (unsafe { report.as_mut() }) else { return };

    if !report.data.is_null() {
        let bytes = ptr::slice_from_raw_parts_mut(report.data, report.len);
        // SAFETY: `data` came from `Box::into_raw` of exactly this many bytes.
        drop(unsafe { Box::from_raw(bytes) });
    }

    report.data = ptr::null_mut();
    report.len = 0;
}

#[unsafe(no_mangle)]
pub extern "C" fn shapeof_version() -> *const c_char {
    const VERSION: &std::ffi::CStr =
        match std::ffi::CStr::from_bytes_with_nul(concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes()) {
            Ok(version) => version,
            Err(_) => panic!("the version has no NUL"),
        };

    VERSION.as_ptr()
}

fn buffer_layout(len: usize) -> Option<Layout> {
    Layout::from_size_align(len, align_of::<shapeof_report>()).ok().filter(|layout| layout.size() != 0)
}

/// Returns storage aligned for a report or input bytes. For zero bytes or an
/// allocation failure, returns null. Release with `shapeof_dealloc`.
#[unsafe(no_mangle)]
pub extern "C" fn shapeof_alloc(len: usize) -> *mut u8 {
    match buffer_layout(len) {
        // SAFETY: the layout is valid and not zero-sized.
        Some(layout) => unsafe { alloc(layout) },
        None => ptr::null_mut(),
    }
}

/// # Safety
/// `p` is null or came from `shapeof_alloc(len)` and has not been released.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shapeof_dealloc(p: *mut u8, len: usize) {
    if let (false, Some(layout)) = (p.is_null(), buffer_layout(len)) {
        // SAFETY: `p` came from `shapeof_alloc` with this layout.
        unsafe { dealloc(p, layout) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discriminants_match_foreign_callers() {
        assert_eq!([SHAPEOF_OPENAI, SHAPEOF_ANTHROPIC, SHAPEOF_PLAIN], [0, 1, 2]);
        assert_eq!([SHAPEOF_OK, SHAPEOF_INVALID_UTF8, SHAPEOF_INVALID_ARGUMENT, SHAPEOF_INTERNAL], [0, 1, 2, 3]);
    }

    fn run(text: &[u8], target: u32) -> (u32, String) {
        let mut out = shapeof_report { status: 9, data: ptr::null_mut(), len: 0 };

        // SAFETY: the text and `out` are valid for the call.
        unsafe { shapeof_infer(text.as_ptr(), text.len(), target, &raw mut out) };

        let report = if out.data.is_null() {
            String::new()
        } else {
            // SAFETY: `shapeof_infer` wrote `len` bytes at `data`.
            String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(out.data, out.len) }).into_owned()
        };

        // SAFETY: `out` was written by `shapeof_infer`.
        unsafe { shapeof_report_free(&raw mut out) };
        (out.status, report)
    }

    #[test]
    fn reports_through_the_abi() {
        let (status, report) = run(br#"{"a": 1}"#, 0);

        assert_eq!(status, SHAPEOF_OK);
        assert!(report.starts_with("{\"schema\":\"{\\n  \\\"type\\\": \\\"object\\\""));
        assert_eq!(run(&[0xff], 0).0, SHAPEOF_INVALID_UTF8);
        assert_eq!(run(b"{}", 7).0, SHAPEOF_INVALID_ARGUMENT);
    }

    #[test]
    #[cfg_attr(miri, ignore = "the byte limit uses a 3 MB buffer and no new pointer operations")]
    fn checks_the_maximum_utf8_length_before_decoding() {
        let limit = 3 * MAX_INPUT_UTF16;
        let mut bytes = vec![b' '; limit + 1];
        let expected = (SHAPEOF_OK, Outcome::TooLarge.report());
        assert_eq!(run(&bytes, SHAPEOF_PLAIN), expected);
        bytes[limit - 1] = 0xff;
        assert_eq!(run(&bytes, SHAPEOF_PLAIN), expected);
        assert_eq!(run(&bytes[..limit], SHAPEOF_PLAIN).0, SHAPEOF_INVALID_UTF8);
        assert_eq!(run(&bytes, 7).0, SHAPEOF_INVALID_ARGUMENT);
    }

    #[test]
    fn allocated_report_owns_its_output() {
        let len = size_of::<shapeof_report>();
        let storage = shapeof_alloc(len);
        #[expect(clippy::cast_ptr_alignment, reason = "shapeof_alloc uses the report alignment")]
        let out = storage.cast::<shapeof_report>();
        assert!(!out.is_null());
        assert!(out.is_aligned());
        assert!(shapeof_alloc(0).is_null());
        // SAFETY: input is null, and out has the size and alignment of a report.
        unsafe {
            shapeof_infer(ptr::null(), 0, SHAPEOF_PLAIN, ptr::null_mut());
            shapeof_infer(ptr::null(), 3 * MAX_INPUT_UTF16 + 1, SHAPEOF_PLAIN, out);
            assert_eq!((*out).status, SHAPEOF_INVALID_ARGUMENT);
            shapeof_report_free(out);
            shapeof_infer(ptr::null(), 0, SHAPEOF_PLAIN, out);
            assert_eq!((*out).status, SHAPEOF_OK);
            assert!(!(*out).data.is_null());
            shapeof_report_free(out);
            assert!((*out).data.is_null());
            assert_eq!((*out).len, 0);
            shapeof_report_free(out);
            shapeof_dealloc(storage, len);
        }
    }
}
