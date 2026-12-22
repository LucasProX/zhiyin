//! Win32 transport. An endpoint instance in session zero creates the mapping.
//! Only that service, SYSTEM and the bound user's SID get access. The desktop
//! controller cannot create a global section or register an audio component.
//! Local test hosts use a different, random name and the creating user's ACL.
use super::wire::{Duplex, Header, Page, SourcePage};
use std::{
    ffi::c_void,
    io,
    mem::size_of,
    ptr::{null_mut, NonNull},
};
type Handle = *mut c_void;
#[repr(C)]
struct Security {
    size: u32,
    sd: Handle,
    inherit: i32,
}
#[link(name = "kernel32")]
extern "system" {
    fn CreateFileMappingW(
        file: Handle,
        sec: *const Security,
        protect: u32,
        hi: u32,
        lo: u32,
        name: *const u16,
    ) -> Handle;
    fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> Handle;
    fn MapViewOfFile(handle: Handle, access: u32, hi: u32, lo: u32, n: usize) -> Handle;
    fn UnmapViewOfFile(view: Handle) -> i32;
    fn VirtualLock(p: Handle, n: usize) -> i32;
    fn VirtualUnlock(p: Handle, n: usize) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn LocalFree(mem: Handle) -> Handle;
    fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
    fn WTSGetActiveConsoleSessionId() -> u32;
    fn GetTickCount64() -> u64;
    fn GetCurrentProcess() -> Handle;
}
#[link(name = "advapi32")]
extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        text: *const u16,
        version: u32,
        sd: *mut Handle,
        len: *mut u32,
    ) -> i32;
    fn GetSecurityInfo(
        h: Handle,
        kind: u32,
        mask: u32,
        owner: *mut Handle,
        group: *mut Handle,
        dacl: *mut Handle,
        sacl: *mut Handle,
        sd: *mut Handle,
    ) -> u32;
    fn IsWellKnownSid(sid: Handle, kind: u32) -> i32;
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(
        token: Handle,
        class: u32,
        data: Handle,
        len: u32,
        needed: *mut u32,
    ) -> i32;
    fn ConvertSidToStringSidW(sid: Handle, wide: *mut *mut u16) -> i32;
}
struct Object(Handle);
impl Drop for Object {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct Descriptor(Handle);
impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn ms() -> u64 {
    unsafe { GetTickCount64() }
}
pub fn session() -> Option<u32> {
    let mut n = 0;
    (unsafe { ProcessIdToSessionId(std::process::id(), &mut n) } != 0).then_some(n)
}
pub fn is_console() -> bool {
    session().is_some_and(|s| s != 0 && s == unsafe { WTSGetActiveConsoleSessionId() })
}

const ACCESS: u32 = 0x20006; // READ_CONTROL | SECTION_MAP_READ | SECTION_MAP_WRITE
fn denied() -> io::Error {
    io::Error::from(io::ErrorKind::PermissionDenied)
}
fn local_name(n: &str) -> io::Result<String> {
    if n.len() != 32 || !n.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(denied());
    }
    Ok(format!(r"Local\Lilt.Simulation.1.{n}"))
}
/// A canonical local/domain account SID, never a group alias or an SDDL fragment.
pub fn valid_owner_sid(sid: &str) -> bool {
    let Some(pieces) = sid.strip_prefix("S-1-5-21-") else {
        return false;
    };
    let mut parts = pieces.split('-');
    (0..4).all(|_| {
        parts.next().is_some_and(|s| {
            !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u32>().is_ok()
        })
    }) && parts.next().is_none()
}
/// Use the actual process token. Environment variables and registry strings
/// on the desktop side must never choose the ACL or namespace.
pub fn current_user_sid() -> io::Result<String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), 8, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Object(token);
        // TOKEN_USER starts with a SID pointer. 256 bytes covers the header
        // plus SECURITY_MAX_SID_SIZE, and usize gives pointer alignment.
        let mut data = [0usize; 256 / size_of::<usize>()];
        let mut n = 0;
        if GetTokenInformation(token.0, 1, data.as_mut_ptr().cast(), 256, &mut n) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut wide = null_mut();
        if ConvertSidToStringSidW(data[0] as Handle, &mut wide) == 0 {
            return Err(io::Error::last_os_error());
        }
        let _allocated = Descriptor(wide.cast());
        let len = (0..=96).find(|i| *wide.add(*i) == 0).ok_or_else(denied)?;
        let sid =
            String::from_utf16(std::slice::from_raw_parts(wide, len)).map_err(|_| denied())?;
        if !valid_owner_sid(&sid) {
            return Err(denied());
        }
        Ok(sid)
    }
}
pub fn capture_guid(id: &str) -> Option<&str> {
    let guid = id.strip_prefix("{0.0.1.00000000}.")?;
    let digits = guid.strip_prefix('{')?.strip_suffix('}')?;
    if digits.len() != 36
        || !digits.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    Some(guid)
}
fn device_name(id: &str) -> io::Result<String> {
    let guid = capture_guid(id).ok_or_else(denied)?;
    Ok(format!(
        r"Global\Lilt.MFX.1.{}",
        guid[1..37].to_ascii_lowercase()
    ))
}
pub fn universal_name(id: &str, owner: &str, session: u32) -> io::Result<String> {
    let guid = capture_guid(id).ok_or_else(denied)?;
    if !valid_owner_sid(owner) || matches!(session, 0 | u32::MAX) {
        return Err(denied());
    }
    Ok(format!(
        r"Global\Lilt.MFX.2.{}.{}.{}",
        guid.to_ascii_lowercase(),
        owner,
        session
    ))
}
pub fn console_id() -> u32 {
    unsafe { WTSGetActiveConsoleSessionId() }
}
fn service_owner(h: Handle) -> bool {
    let mut sd = null_mut();
    let mut sid = null_mut();
    unsafe {
        if GetSecurityInfo(
            h,
            6,
            1,
            &mut sid,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut sd,
        ) != 0
        {
            return false;
        }
        let _guard = Descriptor(sd);
        // WinLocalSystemSid or WinLocalServiceSid, never a normal desktop user.
        !sid.is_null() && (IsWellKnownSid(sid, 22) != 0 || IsWellKnownSid(sid, 23) != 0)
    }
}
pub struct Mapping {
    view: NonNull<Header>,
    _section: Object,
    locked: bool,
    // None is the original single-direction ABI, Some(0) an isolated lab.
    duplex_session: Option<u32>,
}
// SAFETY: the view is kept alive by the section and accessed only via naturally
// aligned atomics. No fixed addresses or process-relative pointers cross IPC.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}
impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            let p = self.view.as_ptr().cast();
            if self.locked {
                VirtualUnlock(p, Self::mapped_size(self.duplex_session));
            }
            UnmapViewOfFile(p);
        }
    }
}
impl Mapping {
    pub fn page(&self) -> &Header {
        unsafe { self.view.as_ref() }
    }
    pub fn frames(&self) -> &[std::sync::atomic::AtomicU64] {
        // Both #[repr(C)] layouts start with Header; mapping lengths and
        // magic checks are selected by the namespace, never by a peer value.
        unsafe {
            if self.duplex_session.is_some() {
                &self.view.cast::<Duplex>().as_ref().frames
            } else {
                &self.view.cast::<Page>().as_ref().frames
            }
        }
    }
    pub fn source(&self) -> Option<&SourcePage> {
        // The second region is mapped ONLY for the v2 namespace. The v1
        // audio DLL still creates mappings with exactly sizeof(Page) bytes.
        self.duplex_session?;
        Some(unsafe { &self.view.cast::<Duplex>().as_ref().source })
    }
    pub fn session_valid(&self) -> bool {
        match self.duplex_session {
            None | Some(0) => true,
            Some(session) => session == console_id(),
        }
    }
    fn mapped_size(duplex_session: Option<u32>) -> usize {
        if duplex_session.is_some() {
            size_of::<Duplex>()
        } else {
            size_of::<Page>()
        }
    }
    fn map(name: &str, acl: Option<&str>, service: bool, rt: bool) -> io::Result<Self> {
        Self::map_layout(name, acl, service, rt, None)
    }
    fn map_layout(
        name: &str,
        acl: Option<&str>,
        service: bool,
        rt: bool,
        duplex_session: Option<u32>,
    ) -> io::Result<Self> {
        let name = wide(name);
        let bytes = Self::mapped_size(duplex_session);
        let (section, new) = unsafe {
            if let Some(sddl) = acl {
                let mut sd = null_mut();
                if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    wide(sddl).as_ptr(),
                    1,
                    &mut sd,
                    null_mut(),
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                let guard = Descriptor(sd);
                let security = Security {
                    size: size_of::<Security>() as u32,
                    sd: guard.0,
                    inherit: 0,
                };
                let h = CreateFileMappingW(
                    (-1isize) as Handle,
                    &security,
                    4,
                    0,
                    bytes as u32,
                    name.as_ptr(),
                );
                let status = io::Error::last_os_error();
                if h.is_null() {
                    return Err(status);
                }
                let new = status.raw_os_error() != Some(183);
                let obj = Object(h);
                if !new && !service {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                (obj, new)
            } else {
                let h = OpenFileMappingW(ACCESS, 0, name.as_ptr());
                if h.is_null() {
                    return Err(io::Error::last_os_error());
                }
                (Object(h), false)
            }
        };
        if service && !service_owner(section.0) {
            return Err(denied());
        }
        let view = unsafe { MapViewOfFile(section.0, 6, 0, 0, bytes) };
        let view = NonNull::new(view.cast::<Header>()).ok_or_else(io::Error::last_os_error)?;
        let mut map = Self {
            view,
            _section: section,
            locked: false,
            duplex_session,
        };
        if rt {
            if unsafe { VirtualLock(view.as_ptr().cast(), bytes) } == 0 {
                return Err(io::Error::last_os_error());
            }
            map.locked = true;
        }
        // New page-file mappings are guaranteed zeroed; all Page fields are
        // integer atomics. Publish the magic last. Never reset another reader.
        if new {
            if let Some(source) = map.source() {
                source.init();
            }
            map.page().init();
        }
        if !map.page().valid() || map.source().is_some_and(|s| !s.valid()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(map)
    }
    pub fn lab_create(token: &str) -> io::Result<Self> {
        Self::map(
            &local_name(token)?,
            Some("D:P(A;;GA;;;SY)(A;;GA;;;OW)"),
            false,
            false,
        )
    }
    pub fn lab_read(token: &str) -> io::Result<Self> {
        Self::map(&local_name(token)?, None, false, true)
    }
    pub fn device_create(id: &str, owner: &str) -> io::Result<Self> {
        if session() != Some(0)
            || !owner.starts_with("S-1-5-21-")
            || owner.len() > 96
            || !owner[2..].bytes().all(|b| b.is_ascii_digit() || b == b'-')
        {
            return Err(denied());
        }
        let sddl = format!("D:P(A;;GA;;;SY)(A;;GA;;;LS)(A;;0x00020006;;;{owner})");
        Self::map(&device_name(id)?, Some(&sddl), true, true)
    }
    pub fn device_open(id: &str) -> io::Result<Self> {
        if !is_console() {
            return Err(denied());
        }
        Self::map(&device_name(id)?, None, true, false)
    }
    pub fn universal_create(id: &str, owner: &str, console: u32) -> io::Result<Self> {
        if session() != Some(0) || console != console_id() {
            return Err(denied());
        }
        let name = universal_name(id, owner, console)?;
        let sddl = format!("D:P(A;;GA;;;SY)(A;;GA;;;LS)(A;;0x00020006;;;{owner})");
        Self::map_layout(&name, Some(&sddl), true, true, Some(console))
    }
    pub fn universal_open(id: &str) -> io::Result<Self> {
        let console = console_id();
        if session() != Some(console) {
            return Err(denied());
        }
        let name = universal_name(id, &current_user_sid()?, console)?;
        Self::map_layout(&name, None, true, false, Some(console))
    }
    pub fn lab_universal(token: &str, create: bool) -> io::Result<Self> {
        local_name(token)?;
        let name = format!(r"Local\Lilt.Simulation.2.{token}");
        Self::map_layout(
            &name,
            create.then_some("D:P(A;;GA;;;SY)(A;;GA;;;OW)"),
            false,
            !create,
            Some(0),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_namespaces_and_fail_closed() {
        assert!(local_name("someone-else").is_err());
        assert!(device_name("{0.0.0.00000000}.{01234567-89ab-4cde-8fab-0123456789ab}").is_err());
        assert!(device_name("{0.0.1.00000000}.{01234567-89ab-4cde-8fab-0123456789ab}").is_ok());
        assert!(Mapping::device_create("id", "WD").is_err());
    }
    #[test]
    fn v2_identity_includes_the_endpoint_session_and_canonical_sid() {
        let endpoint = "{0.0.1.00000000}.{01234567-89ab-4cde-8fab-0123456789ab}";
        let owner = "S-1-5-21-1-2-3-1001";
        let name = universal_name(endpoint, owner, 2).unwrap();
        assert_eq!(
            name,
            universal_name(&endpoint.to_ascii_uppercase(), owner, 2).unwrap()
        );
        assert_ne!(
            name,
            universal_name(&endpoint.replace("89ab", "abcd"), owner, 2).unwrap()
        );
        assert_ne!(
            name,
            universal_name(endpoint, "S-1-5-21-1-2-3-1002", 2).unwrap()
        );
        assert_ne!(name, universal_name(endpoint, owner, 3).unwrap());
        assert_ne!(name, device_name(endpoint).unwrap());
        assert!(universal_name(endpoint, owner, u32::MAX).is_err());
        assert!(universal_name(endpoint, owner, 0).is_err());
        assert!(universal_name(&endpoint.replace("1.000", "0.000"), owner, 2).is_err());
        assert!(universal_name(&format!(r"{endpoint}\other"), owner, 2).is_err());
        for sid in [
            "S-1-5-21-1-2-3-+4",
            "S-1-5-21-1-2-3-04",
            "S-1-5-21-1-2-3-0",
            "S-1-5-21-1-2-3-4294967296",
            "S-1-5-21-1-2-3-4-5",
            "S-1-5-21-1-2-3-4)(A;;GA;;;WD",
            "S-1-5-18",
            "WD",
        ] {
            assert!(universal_name(endpoint, sid, 2).is_err());
        }
        assert_eq!(
            device_name(endpoint).unwrap(),
            r"Global\Lilt.MFX.1.01234567-89ab-4cde-8fab-0123456789ab"
        );
    }
}
