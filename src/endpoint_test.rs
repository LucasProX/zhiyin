//! In-memory host only. Nothing in this module is linked into Lilt.exe.
use crate::{audio, speech, voice};
use lilt_endpoint_core::{Processor, Shared};
use std::sync::Arc;
#[test]
#[ignore = "in-process endpoint path with the local engine, without driver installation"]
fn process_before_capture_fans_out() {
    const RATE: u32 = 48000;
    let ctl = Arc::new(Shared::new(RATE));
    let mut rt = Processor::default();
    rt.attach(ctl.clone());
    let mut pre = [0.125, -0.15, 0.33, 0.5];
    rt.process(&mut pre, 2);
    assert_eq!(pre, [0.125, -0.15, 0.33, 0.5]);
    let original = audio::resample(&audio::demo().unwrap(), 16000, RATE);
    ctl.hold(true);
    for mono in original.chunks(480) {
        let mut stereo: Vec<_> = mono.iter().flat_map(|s| [*s, *s]).collect();
        ctl.heartbeat();
        rt.process(&mut stereo, 2);
        assert!(stereo.iter().all(|s| *s == 0.0));
    }
    ctl.hold(false);
    let mut next = [0.25, -0.5];
    rt.process(&mut next, 2);
    assert_eq!(next, [0.25, -0.5]);
    let (epoch, clip) = ctl.take().expect("missing held phrase");
    assert_eq!(clip, original);
    let en = speech::translate(&audio::resample(&clip, RATE, 16_000)).unwrap();
    assert!(
        en.to_ascii_lowercase().contains("left") && en.to_ascii_lowercase().contains("two"),
        "{en}"
    );
    let (audio, hz) = voice::synthesize(&en).unwrap();
    let english = audio::resample(&audio, hz, RATE);
    assert!(english.iter().any(|v| v.abs() > 0.1));
    assert_eq!(ctl.queue_for(epoch, &english), english.len());
    for expected in english.chunks(480) {
        let mut block = vec![0.0; expected.len() * 2];
        ctl.heartbeat();
        rt.process(&mut block, 2);
        assert!(block
            .as_chunks::<2>()
            .0
            .iter()
            .zip(expected)
            .all(|(pair, x)| *pair == [*x, *x]));
    }
    let mut post = [0.5, -0.125];
    rt.process(&mut post, 2);
    assert_eq!(post, [0.5, -0.125]);
    eprintln!(
        "In-process capture gate, no device: {} original frames muted, {} translated frames, {en}",
        original.len(),
        english.len()
    );
}
