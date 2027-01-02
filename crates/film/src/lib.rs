//! Moving pictures and sound: the files they go into, the encoders that a system may lack,
//! and what is done to them afterwards. Nothing here knows about any desktop.

pub mod bits;
pub mod cut;
pub mod flac;
pub mod h264;
pub mod make;
pub mod mp4;
pub mod nal;
pub mod prores;
pub mod read;
pub mod reel;
pub mod take;
pub mod yuv;

pub type Result<T> = jie_core::codec::Result<T>;
