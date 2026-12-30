use std::{
    ffi::{CStr, CString, OsString, c_char, c_int, c_long, c_uint, c_void},
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::{self, NonNull},
    slice,
};

use libloading::os::windows::Library;
use windows_sys::Win32::System::{
    LibraryLoader::{LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32},
    SystemInformation::GetSystemDirectoryW,
};

const ERRBUF_SIZE: usize = 256;
const SNAPLEN: c_int = 512;
const DLT_EN10MB: c_int = 1;
const PCAP_IF_LOOPBACK: c_uint = 1;
// The multicast bit is set on Ethernet broadcasts as well. Match tagged ARP
// explicitly so the Ethernet addresses and VLAN tags remain visible.
const FILTER: &CStr = c"ether multicast or arp or ((ether[12:2] = 0x8100 or ether[12:2] = 0x88a8 or ether[12:2] = 0x9100) and (ether[16:2] = 0x0806 or ((ether[16:2] = 0x8100 or ether[16:2] = 0x88a8 or ether[16:2] = 0x9100) and ether[20:2] = 0x0806)))";

#[repr(C)]
struct AdapterEntry {
    next: *mut Self,
    name: *const c_char,
    description: *const c_char,
    addresses: *mut c_void,
    flags: c_uint,
}

#[repr(C)]
struct PacketHeader {
    seconds: c_long,
    microseconds: c_long,
    captured_len: c_uint,
    wire_len: c_uint,
}

#[repr(C)]
struct FilterProgram {
    length: c_uint,
    instructions: *mut c_void,
}

type Handle = *mut c_void;

#[derive(Clone)]
pub struct Adapter {
    name: CString,
    pub label: String,
}

impl Adapter {
    pub fn name(&self) -> &CStr {
        &self.name
    }
}

pub struct Npcap {
    _library: Library,
    find_all: unsafe extern "C" fn(*mut *mut AdapterEntry, *mut c_char) -> c_int,
    free_all: unsafe extern "C" fn(*mut AdapterEntry),
    open_live: unsafe extern "C" fn(*const c_char, c_int, c_int, c_int, *mut c_char) -> Handle,
    close: unsafe extern "C" fn(Handle),
    datalink: unsafe extern "C" fn(Handle) -> c_int,
    compile:
        unsafe extern "C" fn(Handle, *mut FilterProgram, *const c_char, c_int, c_uint) -> c_int,
    set_filter: unsafe extern "C" fn(Handle, *mut FilterProgram) -> c_int,
    free_code: unsafe extern "C" fn(*mut FilterProgram),
    set_nonblock: unsafe extern "C" fn(Handle, c_int, *mut c_char) -> c_int,
    next: unsafe extern "C" fn(Handle, *mut *const PacketHeader, *mut *const u8) -> c_int,
    get_error: unsafe extern "C" fn(Handle) -> *const c_char,
}

pub(crate) fn system_directory() -> io::Result<PathBuf> {
    let mut buffer = [0u16; 32_768];
    let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    let path = buffer
        .get(..len)
        .ok_or_else(|| io::Error::other("System directory is too long"))?;
    Ok(PathBuf::from(OsString::from_wide(path)))
}

fn error_buffer(text: &[c_char; ERRBUF_SIZE]) -> io::Error {
    let bytes: Vec<_> = text
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| byte as u8)
        .collect();
    if bytes.is_empty() {
        return io::Error::other("Npcap did not provide an error message");
    }
    io::Error::other(String::from_utf8_lossy(&bytes).into_owned())
}

impl Npcap {
    pub fn load() -> io::Result<Option<Self>> {
        Self::load_from(&system_directory()?)
    }

    fn load_from(system: &Path) -> io::Result<Option<Self>> {
        for path in [
            system.join("Npcap").join("wpcap.dll"),
            system.join("wpcap.dll"),
        ] {
            if !path.try_exists()? {
                continue;
            }
            // Only load from Windows' system directory. Packet.dll is resolved
            // beside Npcap or in System32, never from the working directory.
            let library = unsafe {
                Library::load_with_flags(
                    path,
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            }
            .map_err(io::Error::other)?;
            unsafe {
                let version = library
                    .get::<unsafe extern "C" fn() -> *const c_char>(b"pcap_lib_version")
                    .map_err(io::Error::other)?();
                if version.is_null()
                    || !CStr::from_ptr(version)
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .contains("npcap")
                {
                    continue;
                }
                return Ok(Some(Self {
                    find_all: *library.get(b"pcap_findalldevs").map_err(io::Error::other)?,
                    free_all: *library.get(b"pcap_freealldevs").map_err(io::Error::other)?,
                    open_live: *library.get(b"pcap_open_live").map_err(io::Error::other)?,
                    close: *library.get(b"pcap_close").map_err(io::Error::other)?,
                    datalink: *library.get(b"pcap_datalink").map_err(io::Error::other)?,
                    compile: *library.get(b"pcap_compile").map_err(io::Error::other)?,
                    set_filter: *library.get(b"pcap_setfilter").map_err(io::Error::other)?,
                    free_code: *library.get(b"pcap_freecode").map_err(io::Error::other)?,
                    set_nonblock: *library.get(b"pcap_setnonblock").map_err(io::Error::other)?,
                    next: *library.get(b"pcap_next_ex").map_err(io::Error::other)?,
                    get_error: *library.get(b"pcap_geterr").map_err(io::Error::other)?,
                    _library: library,
                }));
            }
        }
        Ok(None)
    }

    pub fn adapters(&self) -> io::Result<Vec<Adapter>> {
        let mut head = ptr::null_mut();
        let mut error = [0; ERRBUF_SIZE];
        if unsafe { (self.find_all)(&mut head, error.as_mut_ptr()) } != 0 {
            return Err(error_buffer(&error));
        }
        let mut adapters = Vec::new();
        let mut node = head;
        // The strings and linked list belong to Npcap until free_all.
        unsafe {
            while let Some(entry) = node.as_ref() {
                node = entry.next;
                if entry.flags & PCAP_IF_LOOPBACK != 0 || entry.name.is_null() {
                    continue;
                }
                let name = CStr::from_ptr(entry.name).to_owned();
                let label = if entry.description.is_null() {
                    name.to_string_lossy().into_owned()
                } else {
                    CStr::from_ptr(entry.description)
                        .to_string_lossy()
                        .into_owned()
                };
                adapters.push(Adapter { name, label });
            }
            if !head.is_null() {
                (self.free_all)(head);
            }
        }
        Ok(adapters)
    }

    pub fn open(&self, adapter: &Adapter) -> io::Result<Capture<'_>> {
        let mut error = [0; ERRBUF_SIZE];
        let raw =
            unsafe { (self.open_live)(adapter.name.as_ptr(), SNAPLEN, 0, 100, error.as_mut_ptr()) };
        let handle = NonNull::new(raw).ok_or_else(|| error_buffer(&error))?;
        let capture = Capture { api: self, handle };
        if unsafe { (self.datalink)(raw) } != DLT_EN10MB {
            return Err(io::Error::other(
                "The adapter does not expose Ethernet frames",
            ));
        }
        let mut filter = FilterProgram {
            length: 0,
            instructions: ptr::null_mut(),
        };
        if unsafe { (self.compile)(raw, &mut filter, FILTER.as_ptr(), 1, c_uint::MAX) } != 0 {
            return Err(capture.error());
        }
        let applied = unsafe {
            let result = (self.set_filter)(raw, &mut filter);
            (self.free_code)(&mut filter);
            result
        };
        if applied != 0 {
            return Err(capture.error());
        }
        if unsafe { (self.set_nonblock)(raw, 1, error.as_mut_ptr()) } != 0 {
            return Err(error_buffer(&error));
        }
        Ok(capture)
    }
}

pub struct Capture<'a> {
    api: &'a Npcap,
    handle: NonNull<c_void>,
}

impl Capture<'_> {
    pub fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        let send = unsafe {
            self.api
                ._library
                .get::<unsafe extern "C" fn(Handle, *const u8, c_int) -> c_int>(b"pcap_sendpacket")
        }
        .map_err(io::Error::other)?;
        let len = c_int::try_from(frame.len()).map_err(io::Error::other)?;
        if unsafe { send(self.handle.as_ptr(), frame.as_ptr(), len) } != 0 {
            return Err(self.error());
        }
        Ok(())
    }

    fn error(&self) -> io::Error {
        let message = unsafe { (self.api.get_error)(self.handle.as_ptr()) };
        if message.is_null() {
            return io::Error::other("Npcap capture failed");
        }
        io::Error::other(
            unsafe { CStr::from_ptr(message) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    pub fn next(&mut self) -> io::Result<Option<&[u8]>> {
        let mut header = ptr::null();
        let mut bytes = ptr::null();
        match unsafe { (self.api.next)(self.handle.as_ptr(), &mut header, &mut bytes) } {
            0 => Ok(None),
            1 if !header.is_null() && !bytes.is_null() => {
                let len = unsafe { (*header).captured_len } as usize;
                if len > SNAPLEN as usize {
                    return Err(io::Error::other("Npcap returned an invalid capture length"));
                }
                // The packet lives until the next pcap call or capture close.
                Ok(Some(unsafe { slice::from_raw_parts(bytes, len) }))
            }
            _ => Err(self.error()),
        }
    }
}

impl Drop for Capture<'_> {
    fn drop(&mut self) {
        unsafe { (self.api.close)(self.handle.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_missing_npcap_without_a_load_error() {
        let empty = tempfile::tempdir().unwrap();
        assert!(Npcap::load_from(empty.path()).unwrap().is_none());
    }
}
