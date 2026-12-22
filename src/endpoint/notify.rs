//! MMDevice callback lifetime belongs to the session thread. COM callbacks
//! only coalesce changes and wake it. They never touch the bridge or a registry
//! key, wait for another thread, enumerate devices, or retain endpoint strings.
use crate::{endpoint_raw::Apartment, session::Command};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::Sender,
    Arc,
};
use windows::{
    core::{implement, Result, PCWSTR},
    Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::*,
        System::Com::{CoCreateInstance, CLSCTX_ALL},
    },
};

#[implement(IMMNotificationClient)]
struct Changes {
    tx: Sender<Command>,
    posted: Arc<AtomicBool>,
    topology: Arc<AtomicBool>,
}
impl Changes {
    fn topology_changed(&self) {
        self.topology.store(true, Ordering::Release);
        self.queue();
    }
    fn queue(&self) {
        if !self.posted.swap(true, Ordering::AcqRel) {
            let _ = self.tx.send(Command::DevicesChanged);
        }
    }
}
impl IMMNotificationClient_Impl for Changes_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.topology_changed();
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.topology_changed();
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.topology_changed();
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eCapture || flow == eAll {
            self.queue();
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        self.queue();
        Ok(())
    }
}

pub(crate) struct Watch {
    devices: IMMDeviceEnumerator,
    listener: IMMNotificationClient,
    posted: Arc<AtomicBool>,
    topology: Arc<AtomicBool>,
    // Drop COM interfaces before uninitializing this thread.
    _apartment: Apartment,
}
impl Watch {
    pub(crate) fn start(tx: Sender<Command>) -> Option<Self> {
        let apartment = Apartment::open().ok()?;
        let devices: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
        let posted = Arc::new(AtomicBool::new(false));
        let topology = Arc::new(AtomicBool::new(false));
        let listener: IMMNotificationClient = Changes {
            tx,
            posted: posted.clone(),
            topology: topology.clone(),
        }
        .into();
        unsafe { devices.RegisterEndpointNotificationCallback(&listener) }.ok()?;
        Some(Self {
            devices,
            listener,
            posted,
            topology,
            _apartment: apartment,
        })
    }
    pub(crate) fn consumed(&self) -> bool {
        self.posted.store(false, Ordering::Release);
        self.topology.swap(false, Ordering::AcqRel)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = unsafe {
            self.devices
                .UnregisterEndpointNotificationCallback(&self.listener)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_bursts_coalesce_until_scan() {
        let (tx, rx) = std::sync::mpsc::channel();
        let posted = Arc::new(AtomicBool::new(false));
        let sink = Changes {
            tx,
            posted: posted.clone(),
            topology: Arc::new(AtomicBool::new(false)),
        };
        for _ in 0..1000 {
            sink.queue();
        }
        assert!(matches!(rx.try_recv(), Ok(Command::DevicesChanged)));
        assert!(rx.try_recv().is_err());
        assert!(!sink.topology.load(Ordering::Acquire));
        sink.topology_changed();
        assert!(sink.topology.swap(false, Ordering::AcqRel));
        assert!(rx.try_recv().is_err());
        posted.store(false, Ordering::Release);
        sink.topology_changed();
        assert!(matches!(rx.try_recv(), Ok(Command::DevicesChanged)));
        assert!(sink.topology.load(Ordering::Acquire));
    }
    #[test]
    #[ignore = "read-only MMDevice notification subscription on Windows"]
    fn register_and_unregister_without_opening_capture() {
        let (tx, _) = std::sync::mpsc::channel();
        let watch = Watch::start(tx).expect("MMDevice callback");
        watch.consumed();
        drop(watch);
    }
}
