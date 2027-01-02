//! What the small installer does, without its window: fetch the current Setup and its signature, check them, hand the file over.
//!
//! The program is built once and never again, so nothing here may depend on a version: the address is "the latest release", and what
//! comes from there is trusted only for a signature made with our own key (`key.pub`), whoever served it.

#![cfg(windows)]

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::*;
use windows::core::{HSTRING, PCWSTR, w};

const KEY: &[u8; 64] = include_bytes!(concat!(env!("OUT_DIR"), "/key.bin"));
/// Where the files are, in the order they are tried. The second one is there for the day the first is gone: this program cannot be
/// changed once people have it. (A trial build may name its own.)
const BASES: [&str; 2] = match option_env!("RF_SETUP_BASE") {
    Some(b) => [b, b],
    None => ["https://github.com/gelenmedya/rustyfiles/releases/latest/download/", "https://rustyfiles.com/setup/"],
};
/// No Setup is near this size: a server that never stops sending does not fill the disk.
const MOST: u64 = 1 << 30;
/// Tries per address while the line keeps breaking. Each goes on where the last one stopped.
const TRIES: u32 = 5;

#[derive(Debug, PartialEq)]
pub enum Fail {
    Cancelled,
    /// The address could not be reached, or broke off for good.
    Net(String),
    /// Everything came, and it is not ours.
    Signature,
    Disk(String),
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Fail {
        Fail::Disk(e.to_string())
    }
}

/// How far the download is, for the window; `cancel` is the window's answer.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    /// 0 while it is not known.
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

/// The Setup for this PC. The installer itself is x64 and runs on a Windows 11 ARM PC too, which has a Setup of its own.
pub fn asset() -> &'static str {
    use windows::Win32::System::SystemInformation::{IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_ARM64};
    use windows::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};
    let (mut own, mut pc) = (IMAGE_FILE_MACHINE::default(), IMAGE_FILE_MACHINE::default());
    // SAFETY: both places outlive the call
    let asked = unsafe { IsWow64Process2(GetCurrentProcess(), &mut own, Some(&mut pc)) };
    if asked.is_ok() && pc == IMAGE_FILE_MACHINE_ARM64 { "rustyfiles-win-arm64-Setup.exe" } else { "rustyfiles-win-Setup.exe" }
}

/// Fetches `asset` into `to` and checks it. The file comes back open, and nobody can write to it or swap it while it is: what is
/// started is what was checked.
pub fn fetch(asset: &str, to: &Path, progress: &Progress) -> Result<File, Fail> {
    let mut last = Fail::Net(String::new());
    for base in BASES {
        match fetch_from(base, asset, to, progress) {
            Err(Fail::Cancelled) => return Err(Fail::Cancelled),
            Err(Fail::Disk(e)) => return Err(Fail::Disk(e)),
            // (a wrong signature is the graver news: a second address that is only away does not cover it)
            Err(e) if last != Fail::Signature => last = e,
            Err(_) => {}
            Ok(f) => return Ok(f),
        }
    }
    Err(last)
}

fn fetch_from(base: &str, asset: &str, to: &Path, progress: &Progress) -> Result<File, Fail> {
    progress.done.store(0, Ordering::Relaxed);
    progress.total.store(0, Ordering::Relaxed);
    let mut sig = Vec::new();
    get(&format!("{base}{asset}.sig"), 0, 4096, &Progress::default(), &mut |_, b| {
        sig.extend_from_slice(b);
        Ok(())
    })?;
    let mut f = File::create(to)?;
    let mut at = 0u64;
    let mut tries = 0;
    loop {
        let before = at;
        let r = get(&format!("{base}{asset}"), at, MOST, progress, &mut |from, b| {
            // (a server that cannot go on in the middle starts over)
            if from != at {
                f.set_len(from)?;
                f.seek(SeekFrom::Start(from))?;
                at = from;
            }
            f.write_all(b)?;
            at += b.len() as u64;
            progress.done.store(at, Ordering::Relaxed);
            Ok(())
        });
        match r {
            Ok(()) => break,
            Err(Fail::Net(e)) => {
                tries = if at > before { 1 } else { tries + 1 };
                if tries >= TRIES {
                    return Err(Fail::Net(e));
                }
                for _ in 0..10 * tries {
                    if progress.cancel.load(Ordering::Relaxed) {
                        return Err(Fail::Cancelled);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
            Err(e) => return Err(e),
        }
    }
    f.sync_all()?;
    drop(f);
    open_checked(to, asset, &sig, KEY)
}

/// Opens the file so that others can only read it, and checks it through that handle.
pub fn open_checked(path: &Path, asset: &str, sig: &[u8], key: &[u8; 64]) -> Result<File, Fail> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let mut f = File::options().read(true).share_mode(FILE_SHARE_READ).open(path)?;
    let sum = sha256(&mut f)?;
    let sig = unhex::<64>(sig).ok_or(Fail::Signature)?;
    if verify(key, &sha256(&mut message(asset, &sum).as_bytes())?, &sig) { Ok(f) } else { Err(Fail::Signature) }
}

/// What is signed: the file's name goes with its sum, so that one signed file cannot be passed off as another.
pub fn message(asset: &str, sum: &[u8; 32]) -> String {
    let hex: String = sum.iter().map(|b| format!("{b:02x}")).collect();
    format!("rustyfiles setup 1\n{asset}\n{hex}\n")
}

fn unhex<const N: usize>(s: &[u8]) -> Option<[u8; N]> {
    let s = s.trim_ascii();
    if s.len() != N * 2 || !s.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let digit = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
    Some(std::array::from_fn(|i| digit(s[i * 2]) << 4 | digit(s[i * 2 + 1])))
}

pub fn sha256(from: &mut dyn Read) -> Result<[u8; 32], Fail> {
    let wrong = |_| Fail::Disk("SHA-256".into());
    let mut h = BCRYPT_HASH_HANDLE::default();
    // SAFETY: the handle is made here, used on this thread only and destroyed below on every way out
    unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, None, None, 0) }.ok().map_err(wrong)?;
    let mut sum = [0u8; 32];
    let mut buf = vec![0u8; 1 << 18];
    let r = (|| {
        loop {
            let n = from.read(&mut buf)?;
            if n == 0 {
                break;
            }
            unsafe { BCryptHashData(h, &buf[..n], 0) }.ok().map_err(wrong)?;
        }
        unsafe { BCryptFinishHash(h, &mut sum, 0) }.ok().map_err(wrong)
    })();
    let _ = unsafe { BCryptDestroyHash(h) };
    r.map(|()| sum)
}

/// ECDSA P-256 over an SHA-256 sum. `key` is the public point's two halves, `sig` the signature's.
fn verify(key: &[u8; 64], sum: &[u8; 32], sig: &[u8; 64]) -> bool {
    let mut blob = Vec::with_capacity(72);
    blob.extend_from_slice(&BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes());
    blob.extend_from_slice(&32u32.to_le_bytes());
    blob.extend_from_slice(key);
    let mut k = BCRYPT_KEY_HANDLE::default();
    // SAFETY: the blob is a BCRYPT_ECCKEY_BLOB with its key; the handle is destroyed after its one use
    unsafe {
        // (a point that is not on the curve, such as the tree's zeros, is refused here)
        if BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, BCRYPT_ECCPUBLIC_BLOB, &mut k, &blob, 0).is_err() {
            return false;
        }
        let good = BCryptVerifySignature(k, None, sum, sig, BCRYPT_FLAGS(0)).is_ok();
        let _ = BCryptDestroyKey(k);
        good
    }
}

struct Handle(*mut std::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: only ever made from a handle WinHTTP gave out, and closed once
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn net(e: windows::core::Error) -> Fail {
    Fail::Net(format!("0x{:08X}", e.code().0))
}

fn handle(h: *mut std::ffi::c_void) -> Result<Handle, Fail> {
    if h.is_null() { Err(net(windows::core::Error::from_thread())) } else { Ok(Handle(h)) }
}

/// `https://host/path` (and `http://` with a port, which only a trial build's address has) in its parts: secure, host, port, path.
fn parts(url: &str) -> Option<(bool, &str, u16, &str)> {
    let (secure, rest) = match url.strip_prefix("https://") {
        Some(r) => (true, r),
        None => (false, url.strip_prefix("http://")?),
    };
    let (host, path) = rest.split_at(rest.find('/')?);
    let (host, port) = match host.split_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (host, if secure { 443 } else { 80 }),
    };
    Some((secure, host, port, path))
}

/// Reads `url` from byte `from` on, giving `sink` each piece with its place in the file. Ends well only when everything came.
fn get(url: &str, from: u64, most: u64, progress: &Progress, sink: &mut dyn FnMut(u64, &[u8]) -> Result<(), Fail>) -> Result<(), Fail> {
    let (secure, host, port, path) = parts(url).ok_or_else(|| Fail::Net("address".into()))?;
    // SAFETY: every handle is closed by its `Handle`, the request before the connection before the session; strings and buffers outlive
    // the calls they are given to
    unsafe {
        let agent = w!("rustyfiles-installer/1.0");
        let session = handle(WinHttpOpen(agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 30_000, 30_000, 30_000, 30_000).map_err(net)?;
        let connection = handle(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
        // (WinHTTP follows GitHub's redirect, and by itself never from https to http)
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let request = handle(WinHttpOpenRequest(connection.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
        let range: Vec<u16> = if from > 0 { format!("Range: bytes={from}-\r\n").encode_utf16().collect() } else { Vec::new() };
        WinHttpSendRequest(request.0, (!range.is_empty()).then_some(&range[..]), None, 0, 0, 0).map_err(net)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(net)?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as *mut _), &mut size, std::ptr::null_mut())
            .map_err(net)?;
        let start = match status {
            200 => 0,
            206 if from > 0 => from,
            s => return Err(Fail::Net(format!("HTTP {s}"))),
        };
        // (a 32-bit number is plenty: nothing over `MOST` is taken)
        let (mut length, mut size) = (0u32, 4u32);
        let known = WinHttpQueryHeaders(request.0, WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut length as *mut u32 as *mut _), &mut size, std::ptr::null_mut())
            .is_ok();
        let end = known.then_some(start + length as u64);
        if end.is_some_and(|e| e > most) {
            return Err(Fail::Net("size".into()));
        }
        progress.total.store(end.unwrap_or(0), Ordering::Relaxed);
        let mut buf = vec![0u8; 1 << 16];
        let mut at = start;
        loop {
            if progress.cancel.load(Ordering::Relaxed) {
                return Err(Fail::Cancelled);
            }
            let mut got = 0u32;
            WinHttpReadData(request.0, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut got).map_err(net)?;
            if got == 0 {
                break;
            }
            sink(at, &buf[..got as usize])?;
            at += got as u64;
            if at > most {
                return Err(Fail::Net("size".into()));
            }
        }
        // (a line that breaks can look like an end)
        if end.is_some_and(|e| e != at) { Err(Fail::Net("broken off".into())) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made with Python's `cryptography` for this test, its private half thrown away: "hello setup" under the name below.
    const NAME: &str = "rustyfiles-win-Setup.exe";
    include!("test_key.rs");

    fn file(name: &str, what: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("rf-setup-test-{}-{name}", std::process::id()));
        std::fs::write(&p, what).unwrap();
        p
    }

    #[test]
    fn only_the_signed_file_under_its_own_name_is_taken() {
        let key = unhex::<64>(TEST_KEY.as_bytes()).unwrap();
        let good = file("good", b"hello setup");
        let held = open_checked(&good, NAME, TEST_SIG.as_bytes(), &key).unwrap();
        assert!(std::fs::write(&good, b"swapped").is_err(), "the checked file cannot be written to while it is held");
        drop(held);
        let other_name = open_checked(&good, "rustyfiles-win-arm64-Setup.exe", TEST_SIG.as_bytes(), &key);
        assert_eq!(other_name.err(), Some(Fail::Signature));
        for bad in [&b""[..], b"00", b"not hex at all", &[b'0'; 128]] {
            assert_eq!(open_checked(&good, NAME, bad, &key).err(), Some(Fail::Signature));
        }
        assert_eq!(open_checked(&good, NAME, TEST_SIG.as_bytes(), &[0; 64]).err(), Some(Fail::Signature), "the tree's empty key takes nothing");
        let changed = file("changed", b"hello setuq");
        assert_eq!(open_checked(&changed, NAME, TEST_SIG.as_bytes(), &key).err(), Some(Fail::Signature));
        let _ = (std::fs::remove_file(good), std::fs::remove_file(changed));
    }

    #[test]
    fn addresses_come_apart() {
        assert_eq!(parts("https://a.b/c/d.exe"), Some((true, "a.b", 443, "/c/d.exe")));
        assert_eq!(parts("http://127.0.0.1:81/x"), Some((false, "127.0.0.1", 81, "/x")));
        assert_eq!(parts("ftp://a/b"), None);
        assert!(option_env!("RF_SETUP_BASE").is_some() || BASES.iter().all(|b| b.starts_with("https://") && b.ends_with('/')));
    }

    /// A server that drops the line after 100,000 bytes each time and knows ranges: the pieces join to the whole file.
    #[test]
    fn a_broken_download_goes_on_where_it_stopped() {
        let body: Vec<u8> = (0..350_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = body.clone();
        std::thread::spawn(move || {
            for s in listener.incoming() {
                let mut s = s.unwrap();
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                    head.push(b[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let from: usize = head.split("bytes=").nth(1).and_then(|r| r.split('-').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
                let status = if from > 0 { "206 Partial Content" } else { "200 OK" };
                let rest = &served[from..];
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", rest.len());
                let _ = s.write_all(&rest[..rest.len().min(100_000)]);
            }
        });
        let url = format!("http://127.0.0.1:{port}/f");
        let (mut out, mut rounds) = (Vec::new(), 0);
        loop {
            rounds += 1;
            let at = out.len() as u64;
            let r = get(&url, at, MOST, &Progress::default(), &mut |from, b| {
                assert_eq!(from, out.len() as u64);
                out.extend_from_slice(b);
                Ok(())
            });
            match r {
                Ok(()) => break,
                Err(e) => assert!(matches!(e, Fail::Net(_)) && rounds < 10, "{e:?}"),
            }
        }
        assert!(out == body && rounds > 1, "{rounds} rounds, {} bytes", out.len());
    }
}
