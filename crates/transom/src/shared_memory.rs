//! Writes pictures into memory that a client shares.
//!
//! Besides [`gl`](crate::gl), this is the only module that may contain unsafe
//! code. Nothing else can reach memory that another program may change at any
//! time.

#![expect(
    unsafe_code,
    reason = "Smithay has only a pointer to the memory of a client, because a slice \
              of it would be unsound"
)]

use std::{ops::Range, ptr};

use smithay::{
    reexports::wayland_server::protocol::wl_buffer::WlBuffer,
    wayland::shm::{BufferAccessError, with_buffer_contents_mut},
};

/// The bytes of a pixel in all formats that are written here.
pub(crate) const PIXEL: usize = 4;

/// Copies some rows of a picture into a buffer. The picture has rows without
/// gaps, as wide as those of the buffer. What does not fit is left out.
///
/// The unsafe call is sound for these reasons. The pointer is valid for `length`
/// bytes while the closure runs, and every row ends before that. The rows belong
/// to the compositor, so they cannot overlap the memory of the client. No
/// reference to that memory exists, so it does not matter when the client
/// changes it meanwhile. When the client makes its file shorter, Smithay handles
/// the signal that follows and returns an error.
///
/// # Errors
///
/// Fails when the buffer is no shared memory, or when it is not there any more.
pub(crate) fn write(
    buffer: &WlBuffer,
    picture: &[u8],
    rows: Range<i32>,
) -> Result<(), BufferAccessError> {
    let [first, end] = [rows.start, rows.end].map(|row| usize::try_from(row).unwrap_or(0));
    with_buffer_contents_mut(buffer, |memory, length, layout| {
        let numbers = [layout.offset, layout.stride, layout.width, layout.height];
        let [offset, stride, width, height] =
            numbers.map(|number| usize::try_from(number).unwrap_or(0));
        let row = width.saturating_mul(PIXEL).max(1);
        let all = picture.chunks_exact(row).enumerate();
        for (index, row) in all.take(end.min(height)).skip(first) {
            let start = index.saturating_mul(stride).saturating_add(offset);
            if start.saturating_add(row.len()) > length {
                return;
            }
            unsafe { ptr::copy_nonoverlapping(row.as_ptr(), memory.add(start), row.len()) };
        }
    })
}
