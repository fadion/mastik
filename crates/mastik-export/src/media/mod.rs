//! Moving pictures: a picture fill's video clip and the decoder feeding it to the
//! canvas, a prototype take's video, and the H.264 writer both encode through.

pub mod clip;
pub mod clip_feed;
mod h264;
pub mod video;
