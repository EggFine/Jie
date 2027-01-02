//! Recording: not there yet.

use crate::platform::{Result, Spec};
use jie_core::geom::Rect;
use jie_film::take::{Eye, Heard, Press};
use std::sync::mpsc::Receiver;

pub fn eye(_: &Spec, _: Rect) -> Result<Box<dyn Eye>> {
    Err("not yet".into())
}

pub fn ear(_: bool) -> Result<Receiver<Heard>> {
    Err("not yet".into())
}

pub fn press() -> Result<Box<dyn Press>> {
    Err("not yet".into())
}
