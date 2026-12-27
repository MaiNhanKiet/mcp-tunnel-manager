//! Windows process ownership and non-blocking session shutdown.
use std::{
    io,
    ops::{Deref, DerefMut},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};
#[cfg(windows)]
use native::Job;

/// Own only children deliberately launched as MCP/tunnel/install workers.
/// The job handle is not inheritable, so even an unexpected parent exit
/// terminates the whole job rather than leaving an orphaned process tree.
pub(super) struct ManagedChild {
    child: Child,
    #[cfg(windows)]
    job: Job,
}

impl ManagedChild {
    pub(super) fn spawn(cmd: &mut Command) -> io::Result<Self> {
        #[cfg(windows)]
        {
            return native::spawn(cmd);
        }
        #[cfg(not(windows))]
        Ok(Self { child: cmd.spawn()? })
    }
    pub(super) fn stop(&mut self) {
        #[cfg(windows)]
        self.job.terminate();
        // Safe fallback for the root only; never taskkill by process name/PID.
        let _ = self.child.kill();
        let deadline = Instant::now() + Duration::from_millis(300);
        while Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(None) => thread::sleep(Duration::from_millis(10)),
                _ => break,
            }
        }
        // If reaping is delayed, dropping the job is a second OS-level guarantee.
    }
    pub(super) fn output(cmd: &mut Command) -> io::Result<Output> {
        Self::spawn(cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()))?.wait_with_output()
    }
    pub(super) fn wait_with_output(self) -> io::Result<Output> {
        // Keep the job alive until the output has been drained.
        let Self { child, #[cfg(windows)] job } = self;
        let output = child.wait_with_output();
        #[cfg(windows)]
        drop(job);
        output
    }
}
impl Deref for ManagedChild {
    type Target = Child;
    fn deref(&self) -> &Self::Target { &self.child }
}
impl DerefMut for ManagedChild {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.child }
}

#[cfg(windows)]
pub(super) use native::install_shutdown_hook;

#[cfg(windows)]
mod native {
    use super::*;
    use std::{mem::{size_of, zeroed}, os::windows::{io::{AsRawHandle, FromRawHandle, OwnedHandle}, process::CommandExt}, ptr};
    use windows_sys::Win32::{
        Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, WPARAM},
        System::{
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Thread32First, Thread32Next, THREADENTRY32, TH32CS_SNAPTHREAD},
            JobObjects::{AssignProcessToJobObject, CreateJobObjectW, SetInformationJobObject, TerminateJobObject,
                JobObjectExtendedLimitInformation, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE},
            Threading::{OpenThread, ResumeThread, CREATE_NO_WINDOW, CREATE_SUSPENDED, THREAD_SUSPEND_RESUME},
        },
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{WM_ENDSESSION, WM_NCDESTROY, WM_QUERYENDSESSION},
        }
    };
    pub(super) struct Job(OwnedHandle);
    impl Job {
        fn new() -> io::Result<Self> {
            let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
            if handle.is_null() { return Err(io::Error::last_os_error()); }
            let job = Self(unsafe { OwnedHandle::from_raw_handle(handle) });
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if unsafe { SetInformationJobObject(job.handle(), JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(job)
        }
        fn handle(&self) -> HANDLE { self.0.as_raw_handle() }
        fn assign(&self, child: &Child) -> io::Result<()> {
            if unsafe { AssignProcessToJobObject(self.handle(), child.as_raw_handle()) } == 0 {
                Err(io::Error::last_os_error())
            } else { Ok(()) }
        }
        pub(super) fn terminate(&self) {
            let _ = unsafe { TerminateJobObject(self.handle(), 1) };
        }
    }

    // Spawn suspended so even a fast cmd/npx/Node wrapper cannot start a
    // descendant before assignment. Rust closes CreateProcess's primary
    // thread handle, so recover the suspended primary thread via Toolhelp.
    fn resume_primary(pid: u32) -> io::Result<()> {
        let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if raw == INVALID_HANDLE_VALUE { return Err(io::Error::last_os_error()); }
        let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut entry: THREADENTRY32 = unsafe { zeroed() };
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut ok = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
        while ok != 0 {
            if entry.th32OwnerProcessID == pid {
                let raw_thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
                if raw_thread.is_null() { return Err(io::Error::last_os_error()); }
                let primary = unsafe { OwnedHandle::from_raw_handle(raw_thread) };
                let prior = unsafe { ResumeThread(primary.as_raw_handle()) };
                return if prior == 1 { Ok(()) } else if prior == u32::MAX {
                    Err(io::Error::last_os_error())
                } else { Err(io::Error::other("Unexpected primary thread suspend count")) };
            }
            entry.dwSize = size_of::<THREADENTRY32>() as u32;
            ok = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
        }
        Err(io::Error::other("Suspended process has no primary thread"))
    }
    pub(super) fn spawn(cmd: &mut Command) -> io::Result<ManagedChild> {
        let job = Job::new()?;
        let mut child = cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED).spawn()?;
        if let Err(e) = job.assign(&child).and_then(|_| resume_primary(child.id())) {
            // Never leave a suspended process or run an unowned service.
            let _ = child.kill();
            job.terminate();
            return Err(e);
        }
        Ok(ManagedChild { child, job })
    }

    const SUBCLASS_ID: usize = 0x4D435053;
    pub(crate) fn install_shutdown_hook(hwnd: HWND) -> io::Result<()> {
        if unsafe { SetWindowSubclass(hwnd, Some(session_proc), SUBCLASS_ID, 0) } == 0 {
            Err(io::Error::last_os_error())
        } else { Ok(()) }
    }
    unsafe extern "system" fn session_proc(hwnd: HWND, message: u32, wparam: WPARAM,
                                          lparam: LPARAM, _: usize, _: usize) -> LRESULT {
        match message {
            WM_QUERYENDSESSION => 1, // Approve; do not stop anything yet.
            WM_ENDSESSION => {
                if wparam != 0 {
                    // Confirmed shutdown/restart/logoff. No UI, mutex, IPC,
                    // synchronous cleanup or external command on this thread.
                    std::process::exit(0);
                }
                0 // Shutdown cancelled: keep the current session running.
            }
            WM_NCDESTROY => {
                unsafe { RemoveWindowSubclass(hwnd, Some(session_proc), SUBCLASS_ID); }
                unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
            }
            _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::System::{
            JobObjects::{QueryInformationJobObject, JobObjectBasicAccountingInformation, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION},
            Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
        };
        fn active(job: &Job) -> u32 {
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
            assert_ne!(unsafe { QueryInformationJobObject(job.handle(), JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32, ptr::null_mut()) }, 0);
            info.ActiveProcesses
        }
        fn fixture() -> ManagedChild {
            let mut cmd = Command::new("cmd.exe");
            cmd.args(["/D", "/C", "ping.exe -t 127.0.0.1 >nul"])
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            let proc = ManagedChild::spawn(&mut cmd).expect("job spawn");
            let until = Instant::now() + Duration::from_secs(5);
            while active(&proc.job) < 2 && Instant::now() < until {
                thread::sleep(Duration::from_millis(20));
            }
            assert!(active(&proc.job) >= 2, "fixture must own a child and grandchild");
            proc
        }
        #[test]
        fn stop_terminates_owned_tree() {
            let mut proc = fixture();
            proc.stop();
            let until = Instant::now() + Duration::from_secs(3);
            while active(&proc.job) != 0 && Instant::now() < until {
                thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(active(&proc.job), 0);
        }
        #[test]
        fn cancelled_shutdown_preserves_tree() {
            let mut proc = fixture();
            assert_eq!(unsafe { session_proc(ptr::null_mut(), WM_QUERYENDSESSION, 0, 0, 0, 0) }, 1);
            assert_eq!(unsafe { session_proc(ptr::null_mut(), WM_ENDSESSION, 0, 0, 0, 0) }, 0);
            assert!(proc.try_wait().unwrap().is_none());
            assert!(active(&proc.job) >= 2);
            proc.stop();
        }
        #[test]
        fn shutdown_fixture_exit() {
            let Some(dir) = std::env::var_os("MCP_TEST_SHUTDOWN_FIXTURE") else { return; };
            let dir = std::path::PathBuf::from(dir);
            let proc = fixture();
            std::fs::write(dir.join("ready"), proc.id().to_string()).unwrap();
            let until = Instant::now() + Duration::from_secs(10);
            while !dir.join("go").exists() && Instant::now() < until {
                thread::sleep(Duration::from_millis(20));
            }
            assert!(dir.join("go").exists());
            // Simulate the positive message in a test worker ONLY, not Windows shutdown.
            unsafe { session_proc(ptr::null_mut(), WM_ENDSESSION, 1, 0, 0, 0); }
            panic!("confirmed end session must exit");
        }
        #[test]
        fn confirmed_shutdown_kills_tree_on_owner_exit() {
            let dir = std::env::temp_dir().join(format!("mcp-shutdown-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let mut command = Command::new(std::env::current_exe().unwrap());
            command.args(["--exact", "process_lifecycle::native::tests::shutdown_fixture_exit", "--nocapture"])
                .env("MCP_TEST_SHUTDOWN_FIXTURE", &dir)
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            let mut owner = command.spawn().unwrap();
            let until = Instant::now() + Duration::from_secs(8);
            while !dir.join("ready").exists() && Instant::now() < until {
                thread::sleep(Duration::from_millis(20));
            }
            let pid: u32 = std::fs::read_to_string(dir.join("ready")).unwrap().parse().unwrap();
            let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
            assert!(!raw.is_null());
            let child = unsafe { OwnedHandle::from_raw_handle(raw) };
            std::fs::write(dir.join("go"), b"1").unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            let status = loop {
                if let Some(s) = owner.try_wait().unwrap() { break s; }
                if Instant::now() >= until { let _ = owner.kill(); panic!("shutdown blocked"); }
                thread::sleep(Duration::from_millis(20));
            };
            assert!(status.success());
            assert_eq!(unsafe { WaitForSingleObject(child.as_raw_handle(), 5000) }, 0, "owned service still running");
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
