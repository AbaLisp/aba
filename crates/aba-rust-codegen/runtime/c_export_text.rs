mod aba_c_text {
    use super::aba_c_export::{INVALID_ARGUMENT, INVALID_UTF8};

    #[repr(C)]
    pub struct TextView {
        pub(super) data: *const u8,
        pub(super) len: usize,
    }

    impl TextView {
        /// The caller provides readable storage for `len` bytes for this call.
        pub unsafe fn read(&self) -> Result<&str, i32> {
            if self.len == 0 {
                return Ok("");
            }
            if self.data.is_null() || self.len > isize::MAX as usize {
                return Err(INVALID_ARGUMENT);
            }
            let bytes = unsafe { std::slice::from_raw_parts(self.data, self.len) };
            std::str::from_utf8(bytes).map_err(|_| INVALID_UTF8)
        }
    }
}
