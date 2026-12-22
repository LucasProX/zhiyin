//! The only transitions emitted by the VB-CABLE bridge.
#[derive(Debug)]
pub enum Event {
    Pressed,
    Released(Vec<f32>),
    Finished,
    Limit,
    Error(String),
}
