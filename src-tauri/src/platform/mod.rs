//! The preview never constructs the native bridge. Its codecs are tested off Windows.
#[cfg(windows)]
mod clipboard;
pub(crate) mod codec;
mod formats;
mod gate;
mod intent;
#[cfg(windows)]
mod native;
mod placement;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
pub use shell::{
    choose_folder, choose_png, colors, configure_webview, foreground_ours, is_foreground, place,
    prefers_dark, snapshot,
};
#[cfg(windows)]
mod target;

#[cfg(windows)]
pub use clipboard::{Clipboard, sequence};
pub use intent::IntentSnapshot;
#[cfg(windows)]
pub use native::{Event, Platform};
#[cfg(windows)]
pub use target::Target;

pub fn valid_png(bytes: &[u8], expected: Option<(u32, u32)>) -> bool {
    codec::read_png(bytes).is_some_and(|img| expected.is_none_or(|size| size == img.dimensions()))
}
