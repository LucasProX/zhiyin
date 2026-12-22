//! Events passed to the UI session by either microphone backend.
#[derive(Debug)]
pub enum Event {
    Pressed,
    #[cfg(feature = "universal")]
    InputsChanged,
    Released(Vec<f32>),
    #[cfg(feature = "star-pilot")]
    PlaybackStarted,
    #[cfg(feature = "star-pilot")]
    PlaybackSkipped,
    Finished,
    Limit,
    #[cfg(feature = "star-pilot")]
    Rejected(String),
    Error(String),
}
