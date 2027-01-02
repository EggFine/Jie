//! Moving pictures and sound: the files they go into, the encoders that a system may lack,
//! and what is done to them afterwards. Nothing here knows about any desktop.

pub mod mp4;
pub mod nal;

pub type Result<T> = jie_core::codec::Result<T>;
