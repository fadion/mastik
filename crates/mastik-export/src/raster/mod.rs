//! The raster writers: PNG through the CPU renderer, JPEG and WebP encoding the same
//! pixels, and ICO/ICNS holding one render per size (§7.2).

pub mod icon;
pub mod jpeg;
pub mod png;
pub mod webp;
