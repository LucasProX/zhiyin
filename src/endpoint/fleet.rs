//! One hotkey transaction controls every attached microphone. Tickets are
//! per mapping, so never use the source ticket as a secondary's wire ticket.
use super::{Anchor, Controller, Device, RawCapture, LOOP, STOPPED};
use std::time::{Duration, Instant};

struct Port {
    ctl: Controller,
    last: Instant,
    count: u64,
    expected: u32,
    #[cfg(feature = "universal")]
    hfp: Option<Device>,
    #[cfg(feature = "universal")]
    readers: u64,
}
impl Port {
    fn new(ctl: Controller) -> Self {
        Self {
            last: Instant::now(),
            count: ctl.callbacks(),
            expected: 0,
            #[cfg(feature = "universal")]
            hfp: None,
            #[cfg(feature = "universal")]
            readers: ctl.reader_generation(),
            ctl,
        }
    }
    fn update(&mut self) -> bool {
        if !self.ctl.tick() {
            return false;
        }
        let n = self.ctl.callbacks();
        if n != self.count {
            self.count = n;
            self.last = Instant::now();
        }
        self.last.elapsed() < Duration::from_millis(350)
    }
}
pub(super) struct Fleet {
    ports: Vec<Port>,
    // A wire ticket can repeat on a different device. Only this sequence
    // is handed to the translation worker, and it survives a source swap.
    sequence: u64,
    #[cfg(feature = "universal")]
    wired_duplex: bool,
    #[cfg(feature = "universal")]
    watch: Vec<Device>,
    #[cfg(feature = "universal")]
    next_scan: Instant,
    // A v1 source has a private RAW stream. A v2 source contributes one
    // gated mono copy from the ordinary stream, before mute or reinjection.
    pub(super) duplex: bool,
}
impl Fleet {
    pub(super) fn connect(devices: &[Device], anchors: &[Anchor]) -> Result<Self, String> {
        #[cfg(feature = "universal")]
        if devices.is_empty() {
            return Ok(Self::standby());
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut ports = Vec::<Port>::new();
        let mut first_counts = Vec::new();
        loop {
            for (d, a) in devices.iter().zip(anchors) {
                if let Some(err) = a.poll_error() {
                    return Err(format!("{} · {err}", d.name));
                }
            }
            while ports.len() < devices.len() {
                let d = &devices[ports.len()];
                #[cfg(feature = "universal")]
                let opened = if d.duplex {
                    Controller::universal(&d.id)
                } else {
                    Controller::device(&d.id)
                };
                #[cfg(not(feature = "universal"))]
                let opened = Controller::device(&d.id);
                match opened {
                    Ok(c) => {
                        first_counts.push(c.callbacks());
                        ports.push(Port::new(c));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        return Err(format!("另一个 zhiyin 正在使用 {}", d.name))
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                        return Err(format!("无权连接 {} 的音效组件", d.name))
                    }
                    Err(_) => break,
                }
            }
            if ports.iter_mut().any(|p| !p.ctl.tick()) {
                return Err(STOPPED.into());
            }
            let waiting = ports
                .iter()
                .zip(&first_counts)
                .position(|(p, count)| {
                    p.ctl.callbacks().wrapping_sub(*count) < 3 || p.ctl.mode_mask() == 0
                })
                .unwrap_or(ports.len());
            if waiting == devices.len() {
                return Self::from_ports(ports, devices[0].duplex);
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "{} 未收到音效回调，无法开启",
                    devices[waiting].name
                ));
            }
            std::thread::sleep(LOOP);
        }
    }
    fn from_ports(mut ports: Vec<Port>, duplex: bool) -> Result<Self, String> {
        if ports.is_empty() {
            return Err(STOPPED.into());
        }
        for p in &mut ports {
            p.last = Instant::now();
        }
        #[cfg(feature = "universal")]
        if duplex && !ports[0].ctl.set_source(true) {
            return Err("无法启用本机按键取音".into());
        }
        Ok(Self {
            ports,
            duplex,
            sequence: 1,
            #[cfg(feature = "universal")]
            wired_duplex: duplex,
            #[cfg(feature = "universal")]
            watch: vec![],
            #[cfg(feature = "universal")]
            next_scan: Instant::now(),
        })
    }
    #[cfg(test)]
    pub(super) fn lab(ctls: Vec<Controller>, duplex: bool) -> Self {
        Self::from_ports(ctls.into_iter().map(Port::new).collect(), duplex).unwrap()
    }
    pub(super) fn empty(&self) -> bool {
        self.ports.is_empty()
    }
    pub(super) fn tick(&mut self) -> bool {
        self.ports.iter_mut().all(Port::update)
    }
    pub(super) fn ticket(&self) -> u64 {
        self.sequence
    }
    pub(super) fn cancel(&mut self) -> bool {
        self.sequence = self.sequence.wrapping_add(1);
        self.ports.iter_mut().all(|p| p.ctl.cancel())
    }
    pub(super) fn hold(&mut self, down: bool) -> bool {
        // Mute all receivers before asking the source to publish samples.
        if down {
            self.sequence = self.sequence.wrapping_add(1);
        }
        for (index, p) in self.ports.iter_mut().enumerate().rev() {
            if down {
                p.expected = p.ctl.mode_mask();
            }
            let ok = if down && index != 0 {
                p.ctl.mute_only()
            } else {
                p.ctl.hold(down)
            };
            if !ok {
                return false;
            }
        }
        true
    }
    pub(super) fn mute_only(&mut self) -> bool {
        self.sequence = self.sequence.wrapping_add(1);
        self.ports.iter_mut().rev().all(|p| p.ctl.mute_only())
    }
    pub(super) fn stop_source(&mut self) -> bool {
        !self.duplex || self.ports.first_mut().is_none_or(|p| p.ctl.stop_source())
    }
    pub(super) fn muted(&mut self) -> bool {
        // Acknowledgements must cover every recently observed mode on every
        // endpoint for this press. A healthy anchor alone cannot prove this.
        self.ports.iter_mut().fold(true, |ack, p| {
            p.expected |= p.ctl.mode_mask();
            let muted = p.ctl.held_modes();
            ack && p.expected != 0 && muted & p.expected == p.expected
        })
    }
    pub(super) fn voice(&mut self, ticket: u64, pcm: Vec<f32>) -> bool {
        if self.ports.is_empty() || ticket != self.ticket() {
            return false;
        }
        for p in &mut self.ports[1..] {
            if !p.ctl.voice(p.ctl.ticket(), pcm.clone()) {
                self.off();
                return false;
            }
        }
        let primary = &mut self.ports[0].ctl;
        if !primary.voice(primary.ticket(), pcm) {
            self.off();
            return false;
        }
        true
    }
    pub(super) fn overruns(&self) -> u64 {
        self.ports.iter().map(|p| u64::from(p.ctl.overruns())).sum()
    }
    pub(super) fn speaking(&self) -> bool {
        self.ports.iter().any(|p| p.ctl.speaking())
    }
    pub(super) fn off(&mut self) {
        for p in &mut self.ports {
            p.ctl.off();
        }
    }
    pub(super) fn level(&self, raw: Option<&RawCapture>) -> u32 {
        #[cfg(feature = "universal")]
        if self.duplex {
            return self.ports.first().map_or(0, |p| p.ctl.source_level());
        }
        raw.map_or(0, RawCapture::level)
    }
    #[cfg(feature = "universal")]
    pub(super) fn finish_source(&mut self) -> Result<Vec<f32>, String> {
        let (mut mono, hz) = self.ports[0]
            .ctl
            .take_source()?
            .ok_or(crate::endpoint_raw::EMPTY)?;
        let result = crate::audio::resample(&mono, hz, 16000);
        mono.fill(0.);
        if result.is_empty() {
            return Err(crate::endpoint_raw::EMPTY.into());
        }
        Ok(result)
    }
}

#[cfg(feature = "universal")]
impl Fleet {
    pub(super) fn standby() -> Self {
        Self {
            ports: vec![],
            sequence: 1,
            duplex: false,
            wired_duplex: false,
            watch: vec![],
            next_scan: Instant::now(),
        }
    }
    pub(super) fn watch(&mut self, devices: Vec<Device>) {
        self.watch = devices.into_iter().filter(|d| d.passive).collect();
        self.next_scan = Instant::now();
    }
    pub(super) fn current(&self, wired: &[Device]) -> Vec<Device> {
        self.ports
            .iter()
            .filter_map(|p| p.hfp.clone())
            .chain(wired.iter().cloned())
            .collect()
    }
    // A map is created by the Windows APO only when another application
    // requests capture. Never activate an HFP audio client from this loop.
    pub(super) fn follow(&mut self, held: bool) -> Result<bool, String> {
        if self.watch.is_empty() && !self.ports.iter().any(|p| p.hfp.is_some()) {
            return Ok(false);
        }
        let now = Instant::now();
        if now < self.next_scan {
            return Ok(false);
        }
        self.next_scan = now + Duration::from_millis(24);
        self.refresh_with(held, |id| Controller::follow_universal(id).ok().flatten())
    }
    pub(super) fn check_before_play(&mut self, held: bool) -> Result<bool, String> {
        self.next_scan = Instant::now();
        self.follow(held)
    }
    pub(super) fn refresh_with(
        &mut self,
        held: bool,
        mut open: impl FnMut(&str) -> Option<Controller>,
    ) -> Result<bool, String> {
        let watches = &self.watch;
        let active = |p: &Port| {
            p.hfp.as_ref().is_none_or(|d| {
                watches.iter().any(|w| w.id.eq_ignore_ascii_case(&d.id)) && p.ctl.mode_mask() != 0
            })
        };
        let mut incoming = vec![];
        for d in watches {
            if self.ports.iter().any(|p| {
                p.hfp
                    .as_ref()
                    .is_some_and(|m| m.id.eq_ignore_ascii_case(&d.id))
            }) {
                continue;
            }
            let Some(mut ctl) = open(&d.id) else { continue };
            if ctl.mode_mask() == 0 || !ctl.set_source(true) {
                continue;
            }
            if held && !ctl.mute_only() {
                return Err(STOPPED.into());
            }
            let mut port = Port::new(ctl);
            port.hfp = Some(d.clone());
            incoming.push(port);
        }
        let reopened = self
            .ports
            .iter()
            .any(|p| p.hfp.is_some() && p.ctl.reader_generation() != p.readers);
        if !reopened && incoming.is_empty() && self.ports.iter().all(active) {
            return Ok(false);
        }
        self.ports.retain(active);
        for port in &mut self.ports {
            if port.hfp.is_some() {
                port.readers = port.ctl.reader_generation();
            }
        }
        if !self.cancel() {
            return Err(STOPPED.into());
        }
        self.ports.extend(incoming);
        self.ports.sort_by_key(|p| {
            p.hfp
                .as_ref()
                .and_then(|d| {
                    self.watch
                        .iter()
                        .position(|w| w.id.eq_ignore_ascii_case(&d.id))
                })
                .unwrap_or(usize::MAX)
        });
        // The active HFP client is a real consumer. Wired devices with only
        // Lilt's keepalive must never steal its input when the game chose HFP.
        self.duplex = self.ports.first().is_some_and(|p| p.hfp.is_some()) || self.wired_duplex;
        Ok(true)
    }
}
