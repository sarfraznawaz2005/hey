//! Small Windows API wrappers: single-instance mutex, kill-on-close job, RAM, console colors.
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::SystemInformation::{
    GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::CreateMutexW;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Takes the named mutex. Returns false when another process holds it. The handle lives until exit.
pub fn single_instance(name: &str) -> bool {
    let n = wide(name);
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, n.as_ptr());
        if h.is_null() {
            return false;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            return false;
        }
    }
    true
}

/// A job object that kills all its processes (llama-server and the model processes it starts)
/// when Hey exits, even after a crash.
pub struct Job(HANDLE);
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    pub fn new() -> Option<Job> {
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                CloseHandle(h);
                return None;
            }
            Some(Job(h))
        }
    }

    /// # Safety
    /// `process` must be a valid process handle.
    pub unsafe fn assign(&self, process: HANDLE) -> bool {
        unsafe { AssignProcessToJobObject(self.0, process) != 0 }
    }

    /// Kills every process in the job (llama-server and its model processes).
    pub fn terminate(&self) {
        unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// The local date, for example "Tuesday, 2026-12-22".
pub fn today() -> String {
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    day_text(&t)
}

/// The local date of a time in milliseconds since 1970 (a message's `created_at`).
pub fn day_of(ms: i64) -> String {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let n = (ms.max(0) as u64 + 11_644_473_600_000) * 10_000; // 100 ns steps since 1601
    let f = FILETIME {
        dwLowDateTime: n as u32,
        dwHighDateTime: (n >> 32) as u32,
    };
    let (mut utc, mut t): (SYSTEMTIME, SYSTEMTIME) = unsafe { std::mem::zeroed() };
    unsafe {
        FileTimeToSystemTime(&f, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut t);
    }
    day_text(&t)
}

fn day_text(t: &windows_sys::Win32::Foundation::SYSTEMTIME) -> String {
    let day = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    format!(
        "{}, {:04}-{:02}-{:02}",
        day[t.wDayOfWeek as usize % 7],
        t.wYear,
        t.wMonth,
        t.wDay
    )
}

/// The local time for file names, for example "20261222-184512".
pub fn stamp() -> String {
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// (total, available) physical RAM in bytes. `HEY_FAKE_FREE_RAM_MB` overrides "available" for tests.
pub fn ram() -> (u64, u64) {
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut m) };
    let free = std::env::var("HEY_FAKE_FREE_RAM_MB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(m.ullAvailPhys, |mb| mb * 1024 * 1024);
    (m.ullTotalPhys, free)
}

/// The program that listens on this port (IPv4), for example "chrome". For a message only.
pub fn port_user(port: u16) -> Option<String> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    const AF_INET: u32 = 2;
    let mut t = vec![0u32; 16 * 1024];
    let mut size = (t.len() * 4) as u32;
    // The table: the number of rows, then rows of 6 numbers (1 = address, 2 = port, 5 = process).
    let pid = unsafe {
        if GetExtendedTcpTable(
            t.as_mut_ptr().cast(),
            &mut size,
            0,
            AF_INET,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        ) != 0
        {
            return None;
        }
        t[1..]
            .chunks_exact(6)
            .take(t[0] as usize)
            .find(|r| u16::from_be(r[2] as u16) == port)?[5]
    };
    let mut name = [0u16; 1024];
    let mut len = name.len() as u32;
    let ok = unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(h, 0, name.as_mut_ptr(), &mut len);
        CloseHandle(h);
        ok
    };
    if ok == 0 {
        return None;
    }
    let path = String::from_utf16_lossy(&name[..len as usize]);
    Some(
        std::path::Path::new(&path)
            .file_stem()?
            .to_string_lossy()
            .into_owned(),
    )
}

/// RAM (working set, bytes) of all processes started by `pid`, also by its children. Not `pid` itself.
pub fn children_ram(pid: u32) -> u64 {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let mut all: Vec<(u32, u32)> = vec![]; // (process, parent)
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return 0;
        }
        let mut p: PROCESSENTRY32W = std::mem::zeroed();
        p.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut p);
        while more != 0 {
            all.push((p.th32ProcessID, p.th32ParentProcessID));
            more = Process32NextW(snap, &mut p);
        }
        CloseHandle(snap);
    }
    let mut family = vec![pid];
    let mut i = 0;
    while i < family.len() {
        for (p, parent) in &all {
            if *parent == family[i] && !family.contains(p) {
                family.push(*p);
            }
        }
        i += 1;
    }
    family[1..]
        .iter()
        .map(|p| unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, *p);
            if h.is_null() {
                return 0;
            }
            let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let ok = K32GetProcessMemoryInfo(h, &mut c, c.cb);
            CloseHandle(h);
            if ok != 0 { c.WorkingSetSize as u64 } else { 0 }
        })
        .sum()
}

/// Turns on ANSI colors for stderr in the old console. Returns false if that is not possible.
pub fn enable_ansi_stderr() -> bool {
    use windows_sys::Win32::System::Console::{
        ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE,
        SetConsoleMode,
    };
    unsafe {
        let h = GetStdHandle(STD_ERROR_HANDLE);
        let mut mode = 0;
        GetConsoleMode(h, &mut mode) != 0
            && SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
    }
}

/// Waits until a process ends. false = it still runs after `ms`.
pub fn wait_exit(pid: u32, ms: u32) -> bool {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return true; // already gone
        }
        let r = WaitForSingleObject(h, ms);
        CloseHandle(h);
        r == 0
    }
}

/// Starts a hidden process that gets NO handles from us (bInheritHandles = FALSE).
/// std::process::Command passes on every inheritable handle; then the engine kept a copy of the
/// caller's output pipe (via PowerShell too), and `hey ... | more` waited until the engine exited.
pub fn spawn_detached(exe: &std::path::Path, args: &[&str]) -> std::io::Result<()> {
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW,
    };
    let mut cmd = format!("\"{}\"", exe.display());
    for a in args {
        cmd += &format!(" {a}"); // our args have no spaces or quotes
    }
    let mut cmd_w = wide(&cmd);
    // Run in the exe folder, so the engine does not lock the folder the user started hey in.
    let dir_w = wide(
        &exe.parent()
            .unwrap_or(std::path::Path::new("C:\\"))
            .to_string_lossy(),
    );
    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        CreateProcessW(
            std::ptr::null(),
            cmd_w.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            DETACHED_FLAGS,
            std::ptr::null(),
            dir_w.as_ptr(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    unsafe {
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    Ok(())
}

/// Creation flags for a hidden engine started by the CLI: no console window, and its own
/// process group, so Ctrl+C in the terminal does not stop it.
pub const DETACHED_FLAGS: u32 = 0x0800_0000 /* CREATE_NO_WINDOW */ | 0x0000_0200 /* CREATE_NEW_PROCESS_GROUP */;

/// Desktop single instance. The first process gets Some and a thread that calls `on_signal`
/// each time a later `Hey.exe` starts; a later process signals the first one and gets None.
pub fn desktop_instance(name: &str, on_signal: impl Fn() + Send + 'static) -> Option<()> {
    use windows_sys::Win32::System::Threading::{
        CreateEventW, INFINITE, SetEvent, WaitForSingleObject,
    };
    let n = wide(name);
    let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, n.as_ptr()) };
    if h.is_null() {
        return Some(()); // no event: run alone rather than not at all
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            SetEvent(h);
            CloseHandle(h);
        }
        return None;
    }
    let h = h as usize; // HANDLE is not Send; the handle lives until exit
    std::thread::spawn(move || {
        while unsafe { WaitForSingleObject(h as HANDLE, INFINITE) } == 0 {
            on_signal();
        }
    });
    Some(())
}

/// Registers a system-wide hotkey on its own thread and calls `on_press` for each press.
/// Err = the key is taken by another app (or the hotkey is invalid).
pub fn global_hotkey(
    mods: u32,
    vk: u32,
    on_press: impl Fn() + Send + 'static,
) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // A thread hotkey (no window): WM_HOTKEY arrives in this thread's message queue.
        if unsafe { RegisterHotKey(std::ptr::null_mut(), 1, mods | MOD_NOREPEAT, vk) } == 0 {
            let _ = tx.send(false);
            return;
        }
        let _ = tx.send(true);
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
            if msg.message == WM_HOTKEY {
                on_press();
            }
        }
    });
    match rx.recv() {
        Ok(true) => Ok(()),
        _ => Err("Another app already uses this hotkey.".into()),
    }
}

/// A plain Windows message with OK and Cancel, for when Hey has no window of its own. True = OK.
pub fn ask(text: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging as w;
    let flags = w::MB_OKCANCEL | w::MB_ICONWARNING | w::MB_SETFOREGROUND;
    let (text, title) = (wide(text), wide("Hey"));
    // SAFETY: both texts end with a zero and live until the call returns.
    let r = unsafe { w::MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), flags) };
    r == w::IDOK
}

/// Opens a web page in the user's browser. The address can come from a model, so only http and https pass.
pub fn open_url(url: &str) -> Result<(), String> {
    let u = web_url(url)?;
    let r = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(u.as_str()).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    if r as isize > 32 {
        Ok(())
    } else {
        Err("Windows could not open the link.".into())
    }
}

fn web_url(url: &str) -> Result<reqwest::Url, String> {
    reqwest::Url::parse(url)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
        .ok_or_else(|| "Hey opens only web links (http and https).".into())
}

/// Clipboard contents that are plain memory: (format, bytes). Windows makes bitmaps again from the DIB format.
type Clip = Vec<(u32, Vec<u8>)>;

fn with_clipboard<T>(f: impl FnOnce() -> T) -> Option<T> {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, OpenClipboard};
    for _ in 0..20 {
        // Another app can hold it for a moment.
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            let r = f();
            unsafe { CloseClipboard() };
            return Some(r);
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    None
}

fn clip_read() -> Clip {
    use windows_sys::Win32::System::DataExchange::{EnumClipboardFormats, GetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    let mut out = vec![];
    let mut f = 0;
    loop {
        f = unsafe { EnumClipboardFormats(f) };
        if f == 0 {
            return out;
        }
        // Bitmap, metafile, palette, private and drawing handles are not memory.
        if matches!(f, 2 | 3 | 9 | 14 | 0x80..=0x8E | 0x200..=0x3FF) {
            continue;
        }
        unsafe {
            let h = GetClipboardData(f);
            if h.is_null() {
                continue;
            }
            let (p, n) = (GlobalLock(h), GlobalSize(h));
            if !p.is_null() {
                out.push((f, std::slice::from_raw_parts(p as *const u8, n).to_vec()));
                GlobalUnlock(h);
            }
        }
    }
}

fn clip_write(c: &Clip) {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };
    unsafe {
        EmptyClipboard();
        for (f, b) in c {
            let h = GlobalAlloc(GMEM_MOVEABLE, b.len().max(1));
            let p = GlobalLock(h);
            if p.is_null() {
                continue;
            }
            std::ptr::copy_nonoverlapping(b.as_ptr(), p as *mut u8, b.len());
            GlobalUnlock(h);
            if SetClipboardData(*f, h).is_null() {
                GlobalFree(h);
            }
        }
    }
}

fn clip_text(c: &Clip) -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    let b = &c.iter().find(|(f, _)| *f == CF_UNICODETEXT)?.1;
    let w: Vec<u16> = b
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|c| *c != 0)
        .collect();
    Some(String::from_utf16_lossy(&w))
}

/// The selected text of the app in front. Called when the user presses Hey's key: copies with Ctrl+Insert, then puts
/// the old clipboard back. Not Ctrl+C: in a terminal that stops the running program.
pub fn selected_text() -> Option<String> {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_KEYBOARD, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput,
    };
    const CTRL: u16 = 0x11;
    const INSERT: u16 = 0x2D;
    // The keys of the hotkey are still down: the app would see Ctrl+Alt+Insert.
    let end = Instant::now() + Duration::from_secs(2);
    let down = |k: i32| unsafe { GetAsyncKeyState(k) } < 0;
    while [0x10, 0x11, 0x12, 0x5B, 0x5C].into_iter().any(down) {
        if Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let old = with_clipboard(clip_read)?;
    let before = unsafe { GetClipboardSequenceNumber() };
    let key = |vk: u16, flags: u32| {
        let mut i: INPUT = unsafe { std::mem::zeroed() };
        i.r#type = INPUT_KEYBOARD;
        i.Anonymous.ki.wVk = vk;
        i.Anonymous.ki.dwFlags = flags;
        i
    };
    let keys = [
        key(CTRL, 0),
        key(INSERT, KEYEVENTF_EXTENDEDKEY),
        key(INSERT, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP),
        key(CTRL, KEYEVENTF_KEYUP),
    ];
    unsafe { SendInput(4, keys.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    let end = Instant::now() + Duration::from_millis(700);
    while unsafe { GetClipboardSequenceNumber() } == before {
        if Instant::now() > end {
            return None; // nothing was copied, so the clipboard is as it was
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(40)); // some apps write several formats one after the other
    let text = with_clipboard(|| {
        let t = clip_text(&clip_read());
        clip_write(&old);
        t
    })?;
    text.filter(|t| !t.trim().is_empty())
}

/// SHA-256 of a file as lowercase hex, with the Windows CNG hash (no extra crate). Blocking: call it in spawn_blocking.
pub fn sha256_file(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash,
        BCryptHashData,
    };
    let fail = |what: &str| std::io::Error::other(format!("SHA-256 {what} failed"));
    let mut f = std::fs::File::open(path)?;
    let mut h = std::ptr::null_mut();
    if unsafe {
        BCryptCreateHash(
            BCRYPT_SHA256_ALG_HANDLE,
            &mut h,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            0,
            0,
        )
    } != 0
    {
        return Err(fail("start"));
    }
    let mut buf = vec![0u8; 1 << 20];
    let result = loop {
        let n = match f.read(&mut buf) {
            Ok(n) => n,
            Err(e) => break Err(e),
        };
        if n == 0 {
            let mut out = [0u8; 32];
            break if unsafe { BCryptFinishHash(h, out.as_mut_ptr(), 32, 0) } == 0 {
                Ok(out.iter().map(|b| format!("{b:02x}")).collect())
            } else {
                Err(fail("finish"))
            };
        }
        if unsafe { BCryptHashData(h, buf.as_ptr(), n as u32, 0) } != 0 {
            break Err(fail("update"));
        }
    };
    unsafe { BCryptDestroyHash(h) };
    result
}

/// Free bytes for the current user on the drive that holds `dir`.
pub fn free_bytes(dir: &std::path::Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            w.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

/// Turns NTFS compression off for a file or folder. For a new file: in a compressed folder a new file gets it too. A model does not
/// get smaller, but loads about 4 times slower (measured: 9.6 s against 2.5 s). An error is fine: other file systems.
pub fn no_compression(file: &impl std::os::windows::io::AsRawHandle) -> bool {
    use windows_sys::Win32::Storage::FileSystem::COMPRESSION_FORMAT_NONE;
    use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_COMPRESSION};
    let (format, mut n) = (COMPRESSION_FORMAT_NONE, 0u32);
    unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_COMPRESSION,
            (&raw const format).cast(),
            size_of_val(&format) as u32,
            std::ptr::null_mut(),
            0,
            &mut n,
            std::ptr::null_mut(),
        ) != 0
    }
}

pub fn compressed(path: &std::path::Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_COMPRESSED;
    std::fs::metadata(path).is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_COMPRESSED != 0)
}

/// For a folder only the mark for its new files changes. A big file takes minutes. True when it worked.
pub fn uncompress(path: &std::path::Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS; // opens folders too
    let mut o = std::fs::OpenOptions::new();
    o.read(true)
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    o.open(path).is_ok_and(|f| no_compression(&f))
}

/// The bytes a file really takes on the disk.
pub fn disk_size(path: &std::path::Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetCompressedFileSizeW;
    let w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut high = 0u32;
    let low = unsafe { GetCompressedFileSizeW(w.as_ptr(), &mut high) };
    // u32::MAX is also a possible real size: then the file system gives an error or not, and we skip the file.
    (low != u32::MAX).then_some((high as u64) << 32 | low as u64)
}

/// This thread uses the processor and the disk only when nobody else needs them.
pub fn background_thread() {
    use windows_sys::Win32::System::Threading::*;
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}

/// A text value from the registry (HKCU, or HKLM when `machine`). None when missing.
pub fn reg_text(machine: bool, key: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
    };
    let (k, v) = (wide(key), wide(value));
    let mut buf = vec![0u16; 1024];
    let mut n = (buf.len() * 2) as u32;
    let root = if machine {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    };
    let r = unsafe {
        RegGetValueW(
            root,
            k.as_ptr(),
            v.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut n,
        )
    };
    (r == 0).then(|| String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]))
}

/// The most the Recycle Bin of `path`'s drive keeps, in bytes (Explorer's per-drive setting).
/// 0 = the drive deletes for good ("Don't move files to the Recycle Bin").
/// A bigger file is deleted for good by Windows, even with FOF_ALLOWUNDO.
pub fn recycle_capacity(path: &std::path::Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    };
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let p: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut root = [0u16; 260];
    let mut vol = [0u16; 64];
    unsafe {
        if GetVolumePathNameW(p.as_ptr(), root.as_mut_ptr(), 260) == 0
            || GetVolumeNameForVolumeMountPointW(root.as_ptr(), vol.as_mut_ptr(), 64) == 0
        {
            return None;
        }
    }
    // "\\?\Volume{GUID}\" -> "{GUID}"
    let vol = String::from_utf16_lossy(&vol[..vol.iter().position(|&c| c == 0)?]);
    let guid = &vol[vol.find('{')?..=vol.find('}')?];
    let dword = |name: &str| {
        let key = wide(&format!(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\BitBucket\\Volume\\{guid}"
        ));
        let (mut v, mut n) = (0u32, 4u32);
        let r = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut v as *mut u32).cast(),
                &mut n,
            )
        };
        (r == 0).then_some(v)
    };
    if dword("NukeOnDelete") == Some(1) {
        return Some(0);
    }
    match dword("MaxCapacity") {
        Some(mb) => Some(mb as u64 * 1024 * 1024),
        None => {
            // Not set: Windows uses about 5% of the drive.
            let mut total = 0u64;
            (unsafe {
                GetDiskFreeSpaceExW(
                    root.as_ptr(),
                    std::ptr::null_mut(),
                    &mut total,
                    std::ptr::null_mut(),
                )
            } != 0)
                .then_some(total / 20)
        }
    }
}

/// Moves a file or folder to the Recycle Bin, with no dialog. Check `recycle_capacity` first:
/// Windows deletes a file bigger than the bin for good, without asking.
pub fn recycle(path: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW,
        SHFileOperationW,
    };
    // The list of paths ends with two zeros.
    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16;
    match unsafe { SHFileOperationW(&mut op) } {
        0 if op.fAnyOperationsAborted == 0 => Ok(()),
        code => Err(format!(
            "Windows could not move {} to the Recycle Bin (code {code}).",
            path.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_links_open() {
        assert!(web_url("https://example.com/a?b=1&c=2").is_ok());
        for bad in [
            "file:///C:/Windows/notepad.exe",
            "C:\\Windows\\notepad.exe",
            "ms-settings:about",
            "javascript:alert(1)",
            "calc.exe",
            "//host/share",
        ] {
            assert!(web_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn day_of_now_is_today() {
        assert_eq!(day_of(hey_core::db::now_ms()), today());
        assert!(day_of(1_766_491_200_000).ends_with("2025-12-23")); // 12:00 UTC
    }

    /// Reads the real clipboard and puts the same back. `cargo test -p hey --lib -- --ignored clipboard`
    #[test]
    #[ignore]
    fn clipboard_comes_back_the_same() {
        let a = with_clipboard(clip_read).unwrap();
        with_clipboard(|| clip_write(&a)).unwrap();
        let b = with_clipboard(clip_read).unwrap();
        let formats = |c: &Clip| c.iter().map(|(f, b)| (*f, b.len())).collect::<Vec<_>>();
        println!("{} formats", a.len());
        for x in formats(&a) {
            assert!(formats(&b).contains(&x), "{x:?} is lost");
        }
    }

    #[test]
    fn children_ram_counts_a_child() {
        let mut c = std::process::Command::new("ping")
            .args(["-n", "20", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let ram = super::children_ram(std::process::id());
        let _ = c.kill();
        let _ = c.wait();
        assert!(ram > 500_000, "{ram}");
    }

    #[test]
    fn sha256_and_free_space() {
        let dir = std::env::temp_dir().join(format!("hey-win-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("abc.txt");
        std::fs::write(&f, b"abc").unwrap();
        assert_eq!(
            super::sha256_file(&f).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(super::free_bytes(&dir).unwrap() > 0);
        assert!(super::recycle_capacity(&dir).is_some());
        // recycle() is not tested here: each run would put a file in the user's Recycle Bin (checked by hand 2026-12-22).
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// A text value under HKCU without expanding `%VARS%`: (text, REG_SZ or REG_EXPAND_SZ). None = no value.
pub fn reg_get(key: &str, value: &str) -> Option<(String, u32)> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
    };
    let (k, v) = (wide(key), wide(value));
    let (mut ty, mut n) = (0u32, 0u32);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let size = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            v.as_ptr(),
            flags,
            &mut ty,
            std::ptr::null_mut(),
            &mut n,
        )
    };
    if size != 0 {
        return None;
    }
    let mut buf = vec![0u16; n as usize / 2 + 1];
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            v.as_ptr(),
            flags,
            &mut ty,
            buf.as_mut_ptr().cast(),
            &mut n,
        )
    };
    (r == 0).then(|| {
        (
            String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]),
            ty,
        )
    })
}

/// Writes a text value under HKCU (makes the key if needed). `ty` = REG_SZ (1) or REG_EXPAND_SZ (2).
pub fn reg_set(key: &str, value: &str, data: &str, ty: u32) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegSetKeyValueW};
    let (k, v, d) = (wide(key), wide(value), wide(data));
    let r = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            v.as_ptr(),
            ty,
            d.as_ptr().cast(),
            (d.len() * 2) as u32,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(format!("Cannot write HKCU\\{key}\\{value} (error {r})."))
    }
}

/// Removes a value under HKCU. A missing value is fine.
pub fn reg_delete(key: &str, value: &str) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyValueW};
    let (k, v) = (wide(key), wide(value));
    let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr()) };
    if r == 0 || r == 2 || r == 3 {
        Ok(())
    } else {
        Err(format!("Cannot remove HKCU\\{key}\\{value} (error {r})."))
    }
}

/// Removes a whole key under HKCU (only keys that Hey made).
pub fn reg_delete_tree(key: &str) {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
    let k = wide(key);
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) };
}

/// Tells open programs (Explorer, new terminals) that the user's environment changed.
pub fn broadcast_env() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    let e = wide("Environment");
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            e.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            3000,
            std::ptr::null_mut(),
        )
    };
}

/// Windows Credential Manager (generic credential of the current user): a secret by target name.
pub fn cred_read(target: &str) -> Option<String> {
    use windows_sys::Win32::Security::Credentials::{
        CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW,
    };
    let t = wide(target);
    let mut p: *mut CREDENTIALW = std::ptr::null_mut();
    if unsafe { CredReadW(t.as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) } == 0 {
        return None;
    }
    let c = unsafe { &*p };
    let bytes =
        unsafe { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize) };
    let s = String::from_utf8(bytes.to_vec()).ok();
    unsafe { CredFree(p.cast()) };
    s
}

pub fn cred_write(target: &str, secret: &str) -> Result<(), String> {
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredWriteW,
    };
    let mut t = wide(target);
    let mut c: CREDENTIALW = unsafe { std::mem::zeroed() };
    c.Type = CRED_TYPE_GENERIC;
    c.TargetName = t.as_mut_ptr();
    c.CredentialBlobSize = secret.len() as u32;
    c.CredentialBlob = secret.as_ptr() as *mut u8;
    c.Persist = CRED_PERSIST_LOCAL_MACHINE;
    if unsafe { CredWriteW(&c, 0) } != 0 {
        Ok(())
    } else {
        Err(format!(
            "Cannot save the secret in Windows Credential Manager (error {}).",
            unsafe { GetLastError() }
        ))
    }
}

pub fn cred_delete(target: &str) {
    use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW};
    let t = wide(target);
    unsafe { CredDeleteW(t.as_ptr(), CRED_TYPE_GENERIC, 0) };
}

#[cfg(test)]
mod compression_tests {
    #[test]
    fn a_new_file_in_a_compressed_folder_is_not_compressed() {
        use std::os::windows::fs::MetadataExt;
        let d = std::env::temp_dir().join(format!("hey-ntfs-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let ok = std::process::Command::new("compact")
            .arg("/c")
            .arg(&d)
            .output();
        assert!(ok.unwrap().status.success());
        let p = d.join("m.part");
        let mut o = std::fs::OpenOptions::new();
        let f = o.create(true).read(true).write(true).open(&p).unwrap();
        let compressed = || std::fs::metadata(&p).unwrap().file_attributes() & 0x800 != 0;
        let before = compressed();
        super::no_compression(&f);
        let after = compressed();
        drop(f);
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!((before, after), (true, false));
    }
}

#[cfg(test)]
mod cred_tests {
    #[test]
    fn credential_round_trip_on_a_test_name() {
        let t = format!("Hey-test-{}/token", std::process::id());
        assert_eq!(super::cred_read(&t), None);
        super::cred_write(&t, "hf_secret").unwrap();
        assert_eq!(super::cred_read(&t).as_deref(), Some("hf_secret"));
        super::cred_delete(&t);
        assert_eq!(super::cred_read(&t), None);
    }
}
