//! The window: Windows' own task dialog with a progress bar, in Turkish on a Turkish Windows and in English elsewhere.

use std::cell::Cell;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::Arc;

use rf_setup::{Fail, Progress};
use windows::Win32::Foundation::{HWND, LPARAM, S_OK, WPARAM};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::{IDCANCEL, IDRETRY, SendMessageW};
use windows::core::{HRESULT, HSTRING, PCWSTR};

struct Texts {
    fetching: &'static str,
    of: fn(u64, u64) -> String,
    starting: &'static str,
    failed: &'static str,
    net: &'static str,
    signature: &'static str,
    disk: &'static str,
    run: &'static str,
}

const ENGLISH: Texts = Texts {
    fetching: "Downloading rustyfiles",
    of: |a, b| format!("{a} of {b} MB"),
    starting: "Connecting...",
    failed: "rustyfiles could not be installed",
    net: "The download did not finish. Check your internet connection and try again, or get the full installer from rustyfiles.com.",
    signature: "The downloaded file does not carry rustyfiles' signature, so it was not started. Try again later, or get the full installer from rustyfiles.com.",
    disk: "The download could not be saved. Check that there is free space on the disk.",
    run: "The downloaded installer could not be started. An antivirus program may have stopped it.",
};

const TURKISH: Texts = Texts {
    fetching: "rustyfiles indiriliyor",
    of: |a, b| format!("{a} / {b} MB"),
    starting: "Bağlanılıyor...",
    failed: "rustyfiles kurulamadı",
    net: "İndirme tamamlanamadı. İnternet bağlantını denetleyip yeniden dene ya da tam kurulum dosyasını rustyfiles.com'dan indir.",
    signature: "İndirilen dosyada rustyfiles'ın imzası yok, bu yüzden çalıştırılmadı. Daha sonra yeniden dene ya da tam kurulum dosyasını rustyfiles.com'dan indir.",
    disk: "İndirilen dosya kaydedilemedi. Diskte boş yer olduğunu denetle.",
    run: "İndirilen kurulum dosyası başlatılamadı. Bir antivirüs programı durdurmuş olabilir.",
};

fn texts() -> &'static Texts {
    const LANG_TURKISH: u16 = 0x1F;
    // SAFETY: no arguments
    let language = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    if language & 0x3FF == LANG_TURKISH { &TURKISH } else { &ENGLISH }
}

/// A folder of this run's own, gone with it.
struct Folder(PathBuf);

impl Folder {
    fn new() -> std::io::Result<Folder> {
        let p = std::env::temp_dir().join(format!("rustyfiles-installer-{}", std::process::id()));
        // (left by a run that was ended and had the same number)
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir(&p)?;
        Ok(Folder(p))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

enum Stop {
    Cancelled,
    Said(&'static str),
}

pub fn run(silent: bool) -> ExitCode {
    let t = texts();
    loop {
        match once(t, silent) {
            Ok(code) => return ExitCode::from(code),
            Err(Stop::Cancelled) => return ExitCode::from(2),
            Err(Stop::Said(why)) if silent || !again(t, why) => return ExitCode::FAILURE,
            Err(Stop::Said(_)) => {}
        }
    }
}

fn once(t: &Texts, silent: bool) -> Result<u8, Stop> {
    let folder = Folder::new().map_err(|_| Stop::Said(t.disk))?;
    let asset = rf_setup::asset();
    let to = folder.0.join(asset);
    let fetched = if silent { rf_setup::fetch(asset, &to, &Progress::default()) } else { with_window(t, asset, &to) };
    let held = fetched.map_err(|e| match e {
        Fail::Cancelled => Stop::Cancelled,
        Fail::Net(_) => Stop::Said(t.net),
        Fail::Signature => Stop::Said(t.signature),
        Fail::Disk(_) => Stop::Said(t.disk),
    })?;
    let mut setup = Command::new(&to);
    if silent {
        setup.arg("--silent");
    }
    let mut child = setup.spawn().map_err(|_| Stop::Said(t.run))?;
    // (held until here: the file that was checked is the one that started)
    drop(held);
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
    Ok(u8::try_from(code).unwrap_or(1))
}

struct Watch {
    progress: Arc<Progress>,
    answer: Receiver<Result<File, Fail>>,
    result: Cell<Option<Result<File, Fail>>>,
    of: fn(u64, u64) -> String,
    /// The last MB shown: the text is set when it changes, not at every tick.
    shown: Cell<u64>,
}

fn with_window(t: &Texts, asset: &'static str, to: &Path) -> Result<File, Fail> {
    let progress = Arc::new(Progress::default());
    let (tell, answer) = channel();
    let (p, to) = (progress.clone(), to.to_owned());
    let worker = std::thread::spawn(move || {
        let _ = tell.send(rf_setup::fetch(asset, &to, &p));
    });
    let watch = Watch { progress: progress.clone(), answer, result: Cell::new(None), of: t.of, shown: Cell::new(u64::MAX) };
    let (title, main, text) = (HSTRING::from("rustyfiles"), HSTRING::from(t.fetching), HSTRING::from(t.starting));
    let config = TASKDIALOGCONFIG {
        dwFlags: TDF_SHOW_MARQUEE_PROGRESS_BAR | TDF_CALLBACK_TIMER | TDF_ALLOW_DIALOG_CANCELLATION | TDF_CAN_BE_MINIMIZED,
        dwCommonButtons: TDCBF_CANCEL_BUTTON,
        pszContent: PCWSTR(text.as_ptr()),
        pfCallback: Some(on_event),
        lpCallbackData: &watch as *const Watch as isize,
        ..base(&title, &main)
    };
    // SAFETY: the strings and `watch` outlive the dialog, which is over when this returns
    let shown = unsafe { TaskDialogIndirect(&config, None, None, None) };
    if let Some(r) = watch.result.take() {
        return r;
    }
    if shown.is_ok() {
        // closed by the user: the worker sees it at its next piece
        progress.cancel.store(true, Relaxed);
        let _ = worker.join();
        return Err(Fail::Cancelled);
    }
    // (no dialog on this PC: the download goes on without one)
    watch.answer.recv().unwrap_or(Err(Fail::Cancelled))
}

fn base(title: &HSTRING, main: &HSTRING) -> TASKDIALOGCONFIG {
    TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        pszMainInstruction: PCWSTR(main.as_ptr()),
        ..Default::default()
    }
}

/// The dialog's timer (five times a second) moves the bar; the end of the download closes the dialog as its Cancel button would.
unsafe extern "system" fn on_event(hwnd: HWND, event: TASKDIALOG_NOTIFICATIONS, _: WPARAM, _: LPARAM, data: isize) -> HRESULT {
    // SAFETY: `with_window` gives a `Watch` that outlives the dialog, and the dialog calls on its own thread
    let w = unsafe { &*(data as *const Watch) };
    let send = |msg: TASKDIALOG_MESSAGES, a: usize, b: isize| unsafe { SendMessageW(hwnd, msg.0 as u32, Some(WPARAM(a)), Some(LPARAM(b))) };
    match event {
        TDN_CREATED => {
            send(TDM_SET_PROGRESS_BAR_MARQUEE, 1, 0);
        }
        TDN_TIMER => {
            let over = match w.answer.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Disconnected) => Some(Err(Fail::Net(String::new()))),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(r) = over {
                w.result.set(Some(r));
                send(TDM_CLICK_BUTTON, IDCANCEL.0 as usize, 0);
                return S_OK;
            }
            let (done, total) = (w.progress.done.load(Relaxed), w.progress.total.load(Relaxed));
            let mb = done >> 20;
            if total > 0 && done > 0 && w.shown.replace(mb) != mb {
                send(TDM_SET_MARQUEE_PROGRESS_BAR, 0, 0);
                send(TDM_SET_PROGRESS_BAR_POS, (done * 100 / total) as usize, 0);
                let text = HSTRING::from((w.of)(mb, total.div_ceil(1 << 20)));
                send(TDM_SET_ELEMENT_TEXT, TDE_CONTENT.0 as usize, text.as_ptr() as isize);
            }
        }
        _ => {}
    }
    S_OK
}

/// Says what went wrong; true when the user wants another try.
fn again(t: &Texts, why: &str) -> bool {
    let (title, main, text) = (HSTRING::from("rustyfiles"), HSTRING::from(t.failed), HSTRING::from(why));
    let mut config = TASKDIALOGCONFIG {
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION,
        dwCommonButtons: TDCBF_RETRY_BUTTON | TDCBF_CLOSE_BUTTON,
        pszContent: PCWSTR(text.as_ptr()),
        ..base(&title, &main)
    };
    config.Anonymous1.pszMainIcon = TD_ERROR_ICON;
    let mut pressed = 0;
    // SAFETY: the strings outlive the dialog
    unsafe { TaskDialogIndirect(&config, Some(&mut pressed), None, None) }.is_ok() && pressed == IDRETRY.0
}
