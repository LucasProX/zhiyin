//! Timing for the foreground voice sample only. No time corrections are
//! applied to a game stream, a push-to-talk boundary, or an injection test.
use super::*;

pub(super) const INTERRUPTED: &str = "麦克风录音中断，请保持设备连接并重新录制";
pub(super) const UNSTABLE: &str = "麦克风还未稳定，请稍后重新录制";
const CLOCK_ERROR: u32 = AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32;
const BREAK: u32 = AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32;

#[derive(Clone, Copy)]
pub(super) struct TimingPacket {
    pub pos: u64,
    pub qpc: u64,
    pub frames: u32,
    pub flags: u32,
}

#[derive(Default)]
pub(super) struct SampleClock {
    base: Option<(u64, u64)>,
    next: u64,
    unverified: u64,
}

impl SampleClock {
    pub(super) fn timing(&mut self, gate: &mut Gate, pkt: TimingPacket, rate: u32) -> Option<u64> {
        match self.observe(pkt, rate, gate.start != 0) {
            Ok(time) => {
                gate.awaiting_position = self.unverified != 0;
                time
            }
            Err(reason) => {
                gate.fail(reason);
                None
            }
        }
    }

    /// WASAPI reports absolute frame position and QPC in 100 ns units.
    /// Anchor once, then calculate from the absolute frame count to avoid
    /// accumulating rounding error. A warning alone need not mean lost frames.
    fn observe(
        &mut self,
        packet: TimingPacket,
        rate: u32,
        recording: bool,
    ) -> Result<Option<u64>, &'static str> {
        let TimingPacket {
            pos,
            qpc,
            frames,
            flags,
        } = packet;
        let valid = qpc != 0 && flags & CLOCK_ERROR == 0;
        let count = u64::from(frames);
        let hz = u64::from(rate);
        if !recording {
            // Drop unreliable startup packets before signaling readiness.
            // The most recent valid pair anchors the trim at the Record click.
            if !valid {
                // An earlier valid packet may already have signalled ready.
                // Keep tracking the frame count until the user arms the gate.
                if self.base.is_some() {
                    self.unverified += count;
                    self.next = self.next.checked_add(count).ok_or(UNSTABLE)?;
                    if self.unverified > hz / 10 || flags & BREAK != 0 {
                        self.base = None;
                    }
                }
                return Ok(None);
            }
            self.base = Some((pos, qpc));
            self.next = pos.checked_add(count).ok_or(UNSTABLE)?;
            self.unverified = 0;
            return Ok(Some(qpc));
        }
        let (base_pos, base_qpc) = self.base.ok_or(UNSTABLE)?;
        let offset = self.next.checked_sub(base_pos).ok_or(INTERRUPTED)?;
        let time = base_qpc
            .checked_add(offset.checked_mul(TICKS).ok_or(INTERRUPTED)? / hz)
            .ok_or(INTERRUPTED)?;
        if valid {
            // A trustworthy position mismatch is genuine loss, duplication
            // or a device reset. Never concatenate audio across this boundary.
            if pos != self.next || time.abs_diff(qpc) > TICKS / 10 {
                return Err(INTERRUPTED);
            }
            self.unverified = 0;
        } else {
            // Both positions can be undefined on TIMESTAMP_ERROR. Use only
            // received frame counts until the next valid device position.
            self.unverified += count;
            if self.unverified > hz / 10 || flags & BREAK != 0 {
                return Err(INTERRUPTED);
            }
        }
        self.next = self.next.checked_add(count).ok_or(INTERRUPTED)?;
        Ok(Some(time))
    }
}
