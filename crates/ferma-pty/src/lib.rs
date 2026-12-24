//! Platform layer: pseudo-terminals, child processes, signals, process
//! information and a few terminal helpers. All `unsafe` of the daemon and of
//! `fermactl` lives here (CLAUDE.md, invariant 7).
#![allow(unsafe_code)]

use std::ffi::{CStr, OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

/// What to run in a new pseudo-terminal.
#[derive(Clone, Debug, Default)]
pub struct SpawnSpec {
    pub program: PathBuf,
    /// `argv[0]`; a login shell gets "-zsh".
    pub arg0: Option<OsString>,
    pub args: Vec<OsString>,
    /// The whole environment of the child.
    pub env: Vec<(OsString, OsString)>,
    pub cwd: Option<PathBuf>,
    pub cols: u16,
    pub rows: u16,
}

/// A child process attached to the slave side of a pseudo-terminal.
/// The master is non-blocking and close-on-exec.
pub struct Pty {
    master: Option<File>,
    /// The child; kept by pid, so a new fermad that took the session over (FR-SES-10)
    /// waits for it as the old one did: an exec keeps the process, and so the children.
    pid: i32,
    status: Option<ExitStatus>,
}

fn cvt(r: libc::c_int) -> io::Result<libc::c_int> {
    if r == -1 { Err(io::Error::last_os_error()) } else { Ok(r) }
}

fn winsize(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize { ws_row: rows.max(1), ws_col: cols.max(1), ws_xpixel: 0, ws_ypixel: 0 }
}

fn set_flags(fd: RawFd, nonblocking: bool) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor we own; no memory is passed.
    unsafe {
        let fl = cvt(libc::fcntl(fd, libc::F_GETFL))?;
        let fl = if nonblocking { fl | libc::O_NONBLOCK } else { fl & !libc::O_NONBLOCK };
        cvt(libc::fcntl(fd, libc::F_SETFL, fl))?;
        let fd_fl = cvt(libc::fcntl(fd, libc::F_GETFD))?;
        cvt(libc::fcntl(fd, libc::F_SETFD, fd_fl | libc::FD_CLOEXEC))?;
    }
    Ok(())
}

fn open_pair() -> io::Result<(File, File)> {
    // SAFETY: posix_openpt returns a new descriptor or -1; ownership moves to OwnedFd.
    let master = unsafe { OwnedFd::from_raw_fd(cvt(libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY))?) };
    let m = master.as_raw_fd();
    // Close-on-exec at once: a process spawned meanwhile from another thread
    // would otherwise inherit the master and keep the terminal from hanging up.
    set_flags(m, true)?;
    let mut name = [0 as libc::c_char; 128];
    // SAFETY: grantpt/unlockpt take the master descriptor. TIOCPTYGNAME writes at most
    // 128 bytes into the buffer (the size macOS documents for it).
    unsafe {
        cvt(libc::grantpt(m))?;
        cvt(libc::unlockpt(m))?;
        cvt(libc::ioctl(m, libc::TIOCPTYGNAME as _, name.as_mut_ptr()))?;
    }
    // SAFETY: the kernel wrote a NUL-terminated path into the zeroed buffer.
    let path = unsafe { CStr::from_ptr(name.as_ptr()) };
    let slave = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags_noctty()
        .open(Path::new(OsStr::from_bytes(path.to_bytes())))?;
    Ok((File::from(master), slave))
}

trait NoCtty {
    fn custom_flags_noctty(&mut self) -> &mut Self;
}

impl NoCtty for std::fs::OpenOptions {
    fn custom_flags_noctty(&mut self) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.custom_flags(libc::O_NOCTTY)
    }
}

impl Pty {
    pub fn spawn(spec: &SpawnSpec) -> io::Result<Pty> {
        user_temp_dir();
        let (master, slave) = open_pair()?;
        let ws = winsize(spec.cols, spec.rows);
        // SAFETY: TIOCSWINSZ reads a winsize struct that lives on the stack.
        unsafe { cvt(libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &ws))? };
        // UTF-8 aware line editing (erase removes a whole character).
        // SAFETY: termios is plain data filled by tcgetattr before use.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            cvt(libc::tcgetattr(slave.as_raw_fd(), &mut t))?;
            t.c_iflag |= libc::IUTF8;
            cvt(libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &t))?;
        }
        let mut cmd = Command::new(&spec.program);
        if let Some(a0) = &spec.arg0 {
            cmd.arg0(a0);
        }
        cmd.args(&spec.args).env_clear().envs(spec.env.iter().map(|(k, v)| (k, v)));
        if let Some(cwd) = &spec.cwd {
            cmd.current_dir(cwd);
        }
        cmd.stdin(Stdio::from(slave.try_clone()?)).stdout(Stdio::from(slave.try_clone()?)).stderr(Stdio::from(slave));
        // SAFETY: runs in the child between fork and exec. setsid and ioctl are
        // async-signal-safe and touch no memory of the parent; std has already
        // made the slave the child's stdin.
        unsafe {
            cmd.pre_exec(|| {
                // Ignored signals survive exec; a shell started by a launcher that
                // ignores SIGHUP would outlive its closed terminal.
                for sig in [
                    libc::SIGHUP,
                    libc::SIGINT,
                    libc::SIGQUIT,
                    libc::SIGTERM,
                    libc::SIGPIPE,
                    libc::SIGCHLD,
                    libc::SIGALRM,
                    libc::SIGTSTP,
                    libc::SIGTTIN,
                    libc::SIGTTOU,
                    libc::SIGWINCH,
                    libc::SIGUSR1,
                    libc::SIGUSR2,
                ] {
                    libc::signal(sig, libc::SIG_DFL);
                }
                let mut empty: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut empty);
                libc::sigprocmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut());
                cvt(libc::setsid())?;
                cvt(libc::ioctl(0, libc::TIOCSCTTY as _, 0))?;
                Ok(())
            });
        }
        let child = cmd.spawn()?;
        Ok(Pty { master: Some(master), pid: child.id() as i32, status: None })
    }

    /// The session a previous fermad handed over: its master descriptor (kept open
    /// across the exec) and its child.
    pub fn adopt(master: RawFd, pid: i32) -> io::Result<Pty> {
        // SAFETY: F_GETFD only checks that the descriptor is open.
        if master < 0 || unsafe { libc::fcntl(master, libc::F_GETFD) } == -1 {
            return Err(io::Error::other(format!("descriptor {master} is not open")));
        }
        // SAFETY: the descriptor is open, came through exec from the fermad that owned it,
        // and the caller checked that no other session or file here refers to it.
        let master = unsafe { File::from_raw_fd(master) };
        set_flags(master.as_raw_fd(), true)?;
        Ok(Pty { master: Some(master), pid, status: None })
    }

    /// Master descriptor for registration with a poller; -1 after [`Pty::close`].
    pub fn fd(&self) -> RawFd {
        self.master.as_ref().map_or(-1, |m| m.as_raw_fd())
    }

    pub fn pid(&self) -> i32 {
        self.pid
    }

    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &mut self.master {
            Some(m) => m.read(buf),
            None => Ok(0),
        }
    }

    /// The program takes keys one by one, not lines: the editor of a shell, not its `read`.
    pub fn takes_keys(&self) -> bool {
        // SAFETY: termios is plain data filled by tcgetattr before use; a closed descriptor (-1)
        // is refused.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            libc::tcgetattr(self.fd(), &mut t) == 0 && t.c_lflag & libc::ICANON == 0
        }
    }

    /// The program wrote something that was not read yet.
    pub fn has_output(&self) -> bool {
        let mut p = libc::pollfd { fd: self.fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: poll reads and writes the one pollfd on the stack and does not wait; a
        // negative descriptor (closed) is passed over.
        unsafe { libc::poll(&mut p, 1, 0) > 0 && p.revents & libc::POLLIN != 0 }
    }

    pub fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match &mut self.master {
            Some(m) => m.write(buf),
            None => Err(io::Error::from(io::ErrorKind::BrokenPipe)),
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let ws = winsize(cols, rows);
        // SAFETY: TIOCSWINSZ reads a winsize struct on the stack; the kernel sends SIGWINCH.
        unsafe { cvt(libc::ioctl(self.fd(), libc::TIOCSWINSZ, &ws))? };
        Ok(())
    }

    /// Process group in the foreground of the terminal.
    pub fn foreground_group(&self) -> Option<i32> {
        self.master.as_ref()?;
        // SAFETY: tcgetpgrp only reads the descriptor.
        let g = unsafe { libc::tcgetpgrp(self.fd()) };
        (g > 0).then_some(g)
    }

    /// Closes the master: the kernel sends SIGHUP to the session.
    pub fn close(&mut self) {
        self.master = None;
    }

    pub fn is_closed(&self) -> bool {
        self.master.is_none()
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        // No program (`closed(0)`): waitpid(0) would take any child of this process group.
        if self.status.is_some() || self.pid <= 0 {
            return Ok(self.status);
        }
        let mut raw = 0;
        // SAFETY: waitpid writes the status into an integer we own.
        let r = unsafe { libc::waitpid(self.pid, &mut raw, libc::WNOHANG) };
        match r {
            0 => Ok(None),
            -1 => Err(io::Error::last_os_error()),
            _ => {
                self.status = Some(ExitStatus::from_raw(raw));
                Ok(self.status)
            }
        }
    }

    /// Exit code of the child if it has exited (128 + signal when killed), without
    /// reaping it: the zombie keeps its pid, and so its session and group ids,
    /// from being reused until [`Pty::reap`].
    pub fn exit_code(&self) -> Option<i32> {
        if self.pid <= 0 {
            return None;
        }
        // SAFETY: siginfo_t is plain data filled by waitid; WNOWAIT leaves the child waitable.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let r = libc::waitid(
                libc::P_PID,
                self.pid() as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            );
            if r != 0 || info.si_pid == 0 {
                return None;
            }
            match info.si_code {
                libc::CLD_EXITED => Some(info.si_status),
                libc::CLD_KILLED | libc::CLD_DUMPED => Some(128 + info.si_status),
                // Stopped, or going on again: macOS tells of these too, though only ends are asked for.
                _ => None,
            }
        }
    }

    /// Collects the exited child. Call when the session is forgotten.
    pub fn reap(&mut self) {
        let _ = self.try_wait();
    }
}

impl Pty {
    /// A session handed over while it was being closed: no master any more, only the
    /// child to wait for. With pid 0: no program at all (a pinned tab asleep, FR-SES-12).
    pub fn closed(pid: i32) -> Pty {
        Pty { master: None, pid, status: None }
    }
}

/// Keeps `fd` open across exec (`inherit`) or closes it there again (FR-SES-10).
pub fn set_inherited(fd: RawFd, inherit: bool) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor the caller owns; no memory is passed.
    unsafe {
        let fl = cvt(libc::fcntl(fd, libc::F_GETFD))?;
        let fl = if inherit { fl & !libc::FD_CLOEXEC } else { fl | libc::FD_CLOEXEC };
        cvt(libc::fcntl(fd, libc::F_SETFD, fl))?;
    }
    Ok(())
}

/// A descriptor a previous fermad passed through exec, owned from now on; None when
/// `fd` is not open.
pub fn inherited_fd(fd: RawFd) -> Option<OwnedFd> {
    // SAFETY: F_GETFD only checks that the descriptor is open.
    if unsafe { libc::fcntl(fd, libc::F_GETFD) } == -1 {
        return None;
    }
    // SAFETY: the descriptor is open and was handed over to this process alone.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    set_inherited(fd.as_raw_fd(), false).ok()?;
    Some(fd)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Hangup,
    Terminate,
    Kill,
}

/// Sends a signal to a process group. Errors (group already gone) are ignored.
pub fn signal_group(pgid: i32, sig: Signal) {
    if pgid <= 1 {
        return;
    }
    let s = match sig {
        Signal::Hangup => libc::SIGHUP,
        Signal::Terminate => libc::SIGTERM,
        Signal::Kill => libc::SIGKILL,
    };
    // SAFETY: killpg has no memory arguments; pgid > 1 never targets init or "all".
    unsafe {
        libc::killpg(pgid, s);
    }
}

/// Live processes of the session `sid` as (pid, process group). The caller keeps
/// the session leader unreaped (see [`Pty::exit_code`]), so `sid` cannot be reused
/// by an unrelated session while this matters.
pub fn session_members(sid: i32) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    if sid <= 1 {
        return out;
    }
    for pid in all_processes().into_iter().filter(|&pid| pid > 1) {
        // SAFETY: getsid and getpgid only read kernel state of the given pid.
        let (s, g) = unsafe { (libc::getsid(pid), libc::getpgid(pid)) };
        if s == sid && g > 1 {
            out.push((pid, g));
        }
    }
    out
}

/// Processes of the group `pgid`: one system call, not a pass over all there are.
pub fn group_members(pgid: i32) -> Vec<i32> {
    // sys/proc_info.h; not in libc.
    const PROC_PGRP_ONLY: u32 = 2;
    let mut pids = vec![0i32; 64];
    let bytes = std::mem::size_of_val(pids.as_slice()) as libc::c_int;
    // SAFETY: proc_listpids writes at most `bytes` bytes of pids and returns how many it wrote.
    let got = unsafe { libc::proc_listpids(PROC_PGRP_ONLY, pgid as u32, pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(usize::try_from(got).unwrap_or(0) / std::mem::size_of::<i32>());
    pids.retain(|&pid| pid > 0);
    pids
}

/// Process groups with live processes in the session `sid`.
pub fn session_groups(sid: i32) -> Vec<i32> {
    let mut groups: Vec<i32> = session_members(sid).into_iter().map(|(_, g)| g).collect();
    groups.sort_unstable();
    groups.dedup();
    groups
}

/// The foreground process group of the terminal that process `pid` belongs to (macOS
/// `proc_pidinfo`): what runs in front in a session, known from its shell's pid alone.
pub fn terminal_foreground(pid: i32) -> Option<i32> {
    // SAFETY: the struct is plain data; proc_pidinfo writes at most its size.
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let n = libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut info as *mut libc::proc_bsdinfo).cast(), size);
        (n == size && info.e_tpgid > 0).then_some(info.e_tpgid as i32)
    }
}

/// The file systems that are not on this Mac (macOS `getfsstat`, mounts without `MNT_LOCAL`):
/// network shares and the folders autofs mounts on first access, each as its mount point and
/// device. Looking a name up on one of them, its mount point included, can wait for a host.
pub fn network_mounts() -> Vec<(PathBuf, u64)> {
    // SAFETY: with a null buffer getfsstat only counts the mounts; then it writes at most
    // the size of the buffer it is given, and the names it fills are NUL-terminated. fsid_t
    // is a C struct of two ints, read as such.
    unsafe {
        let n = libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT);
        if n <= 0 {
            return Vec::new();
        }
        let mut buf: Vec<libc::statfs> = vec![std::mem::zeroed(); n as usize + 4];
        let size = (buf.len() * std::mem::size_of::<libc::statfs>()) as libc::c_int;
        let n = libc::getfsstat(buf.as_mut_ptr(), size, libc::MNT_NOWAIT);
        buf.truncate(n.max(0) as usize);
        buf.iter()
            .filter(|s| s.f_flags & libc::MNT_LOCAL as u32 == 0)
            .map(|s| {
                let dir = PathBuf::from(OsStr::from_bytes(CStr::from_ptr(s.f_mntonname.as_ptr()).to_bytes()));
                // The first half of the file system id is the device `stat` gives its files
                // (`st_dev`, widened as `MetadataExt::dev` widens it).
                (dir, std::mem::transmute::<libc::fsid_t, [i32; 2]>(s.f_fsid)[0] as u64)
            })
            .collect()
    }
}

/// A file or folder whose data is in the cloud (iCloud Drive with "Optimise Mac Storage",
/// SF_DATALESS): opening it or looking into it waits for the download.
pub fn is_dataless(m: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    m.st_flags() & SF_DATALESS != 0
}

/// What `resolve` must not look at or into: a folder of a file system that is not local
/// (MNT_LOCAL off: network disks and automounts, by device), their mount points and /net and
/// /Network (by path, in any case: APFS by default does not tell /NET from /net).
pub fn not_local() -> impl Fn(&Path, u64) -> bool {
    let mounts = network_mounts();
    let devs: Vec<u64> = mounts.iter().map(|(_, d)| *d).collect();
    let points: Vec<String> = mounts
        .iter()
        .map(|(m, _)| m.to_string_lossy().to_lowercase())
        .filter(|m| m != "/")
        .chain(["/net".to_string(), "/network".to_string()])
        // The same places through the firmlinks of the data volume: /System/Volumes/Data/Volumes/x
        // is /Volumes/x, and its folder is on the local data volume, so the device of the
        // folder does not catch it.
        .flat_map(|m| [format!("/system/volumes/data{m}"), m])
        .collect();
    move |p: &Path, dev: u64| {
        let low = p.to_string_lossy().to_lowercase();
        devs.contains(&dev) || points.iter().any(|m| low == *m || low.starts_with(&format!("{m}/")))
    }
}

/// The real path of `path` when it is local all the way: no look at a network disk, an
/// automount (a look at /net/host mounts it) or a file whose data is in the cloud, however the
/// path gets there (`..`, symlinks). None otherwise.
pub fn local_path(path: &Path) -> Option<PathBuf> {
    resolve(path, &not_local())
}

/// `path` with its `.`, `..` and symlinks resolved a component at a time, each step checked
/// by `remote` before anything is looked at there: a realpath that never looks at a network
/// disk or into an automount (a look at /net/host mounts it). `remote` gets the path about to
/// be looked at and the device of the folder it is in, already looked at: a folder on a
/// device that is not local is never looked into, however its name is spelled. None when the
/// path is not absolute, reaches a remote place, or does not resolve.
pub fn resolve(path: &Path, remote: &dyn Fn(&Path, u64) -> bool) -> Option<PathBuf> {
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::os::unix::fs::MetadataExt;
    use std::path::Component;
    let parts = |p: &Path| -> Option<VecDeque<OsString>> {
        p.components()
            .filter(|c| !matches!(c, Component::RootDir | Component::CurDir))
            .map(|c| match c {
                Component::ParentDir => Some(OsString::from("..")),
                Component::Normal(n) => Some(n.to_os_string()),
                _ => None,
            })
            .collect()
    };
    if !path.is_absolute() {
        return None;
    }
    let root_dev = std::fs::symlink_metadata("/").ok()?.dev();
    let mut out = PathBuf::from("/");
    // Devices of the folders in `out`, from the root: the one `out` is on is the last.
    let mut devs = vec![root_dev];
    let mut rest = parts(path)?;
    let mut links = 0;
    while let Some(name) = rest.pop_front() {
        if name == ".." {
            if out.pop() {
                devs.pop();
            }
            continue;
        }
        let next = out.join(&name);
        if remote(&next, *devs.last()?) {
            return None;
        }
        let meta = std::fs::symlink_metadata(&next).ok()?;
        if is_dataless(&meta) {
            return None;
        }
        if !meta.file_type().is_symlink() {
            out = next;
            devs.push(meta.dev());
            continue;
        }
        links += 1;
        if links > 32 {
            return None;
        }
        let target = std::fs::read_link(&next).ok()?;
        if target.is_absolute() {
            out = PathBuf::from("/");
            devs.truncate(1);
        }
        for p in parts(&target)?.into_iter().rev() {
            rest.push_front(p);
        }
    }
    Some(out)
}

/// Current directory of a process (macOS `proc_pidinfo`).
pub fn process_cwd(pid: i32) -> Option<PathBuf> {
    // SAFETY: the struct is plain data; proc_pidinfo writes at most its size.
    unsafe {
        let mut info: libc::proc_vnodepathinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
        let n = libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&mut info as *mut libc::proc_vnodepathinfo).cast(),
            size,
        );
        if n != size {
            return None;
        }
        let path = CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr().cast());
        Some(PathBuf::from(OsStr::from_bytes(path.to_bytes())))
    }
}

/// Short name of a process executable.
pub fn process_name(pid: i32) -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: proc_name writes at most the given size into the buffer.
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

/// The file process `pid` runs, links followed; None when it is gone (an update took it away).
pub fn process_path(pid: i32) -> Option<PathBuf> {
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: proc_pidpath writes at most the given size into the buffer.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| PathBuf::from(OsStr::from_bytes(&buf[..n as usize])))
}

/// A process above this one (`programs_above`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Program {
    pub pid: i32,
    /// The file it was started from; it may be gone (an update of it).
    pub path: std::path::PathBuf,
    pub args: Vec<String>,
}

/// The processes above this one, nearest first, without `launchd`.
pub fn programs_above() -> Vec<Program> {
    let mut out = Vec::new();
    // SAFETY: getppid has no arguments and cannot fail.
    let mut pid = unsafe { libc::getppid() };
    // A chain is short; a parent that ended and whose number was taken cannot make it endless.
    while pid > 1 && out.len() < 64 {
        let (path, args) = started_as(pid).unwrap_or_default();
        out.push(Program { pid, path, args });
        pid = process_info(pid).map_or(0, |i| i.pbi_ppid as i32);
    }
    out
}

/// The file and the arguments process `pid` was started with (`KERN_PROCARGS2`): the kernel keeps
/// them, also when the file is gone.
pub fn started_as(pid: i32) -> Option<(std::path::PathBuf, Vec<String>)> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut len = 0usize;
    // SAFETY: with a null buffer sysctl tells the size; then it writes at most `len` bytes.
    let buf = unsafe {
        if libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut len, std::ptr::null_mut(), 0) != 0 {
            return None;
        }
        let mut buf = vec![0u8; len];
        if libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) != 0 {
            return None;
        }
        buf.truncate(len);
        buf
    };
    // The number of arguments, the file, zeros up to the arguments, each ended by a zero.
    let count = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?);
    let mut words = buf[4..].split(|&b| b == 0);
    let path = std::path::PathBuf::from(OsStr::from_bytes(words.next()?));
    let args = words.skip_while(|w| w.is_empty()).take(usize::try_from(count).unwrap_or(0));
    Some((path, args.map(|w| String::from_utf8_lossy(w).into_owned()).collect()))
}

fn process_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    // SAFETY: proc_bsdinfo is plain data; proc_pidinfo writes at most the given size.
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let p = (&mut info as *mut libc::proc_bsdinfo).cast();
        (libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, p, size) == size).then_some(info)
    }
}

/// Process `pid` is given no input (/dev/null): what a shell without job control starts in the
/// background, in its own group (POSIX). One that waits for the user has the terminal there.
pub fn has_no_input(pid: i32) -> bool {
    /// `vnode_fdinfowithpath` of <sys/proc_info.h>: `proc_fileinfo` first.
    #[repr(C)]
    struct FdPath {
        file: [u64; 3],
        vnode: libc::vnode_info_path,
    }
    const PROC_PIDFDVNODEPATHINFO: libc::c_int = 2;
    // SAFETY: the struct is plain data of the layout the kernel fills; proc_pidfdinfo writes at
    // most its size and tells how much it wrote.
    unsafe {
        let mut info: FdPath = std::mem::zeroed();
        let size = std::mem::size_of::<FdPath>() as libc::c_int;
        let n = libc::proc_pidfdinfo(pid, 0, PROC_PIDFDVNODEPATHINFO, (&mut info as *mut FdPath).cast(), size);
        n == size && CStr::from_ptr(info.vnode.vip_path.as_ptr().cast()).to_bytes() == b"/dev/null"
    }
}

/// The terminal session of process `pid` (the pid of its leader); None when it is gone.
pub fn session_of(pid: i32) -> Option<i32> {
    // SAFETY: getsid only reads kernel state of the given pid.
    Some(unsafe { libc::getsid(pid) }).filter(|&s| pid > 0 && s > 0)
}

/// When process `pid` started, in microseconds (Unix): with the number it names one process for
/// good. None when there is no such process.
pub fn process_started(pid: i32) -> Option<u64> {
    process_info(pid).map(|i| i.pbi_start_tvsec * 1_000_000 + i.pbi_start_tvusec)
}

/// Per-user temporary directory (`confstr(_CS_DARWIN_USER_TEMP_DIR)`), not `$TMPDIR`.
///
/// Computed once. The first `confstr` call for this directory, made while another
/// thread forks, gets the forked child killed with SIGKILL (seen on macOS 27 in
/// parallel tests), so [`Pty::spawn`] makes sure it has run before forking.
pub fn user_temp_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(darwin_temp_dir).clone()
}

fn darwin_temp_dir() -> PathBuf {
    let mut buf = [0u8; 1024];
    // SAFETY: confstr writes at most buf.len() bytes including the terminating NUL.
    let n = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr().cast(), buf.len()) };
    if n == 0 || n > buf.len() {
        return std::env::temp_dir();
    }
    PathBuf::from(OsStr::from_bytes(&buf[..n - 1]))
}

/// Login shell of the user: `$SHELL`, else the password database, else /bin/zsh.
pub fn user_shell() -> PathBuf {
    if let Some(s) = std::env::var_os("SHELL").filter(|s| !s.is_empty()) {
        return PathBuf::from(s);
    }
    // SAFETY: getpwuid returns a pointer into static storage or NULL; we copy the string at once.
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if !pw.is_null() && !(*pw).pw_shell.is_null() {
            let s = CStr::from_ptr((*pw).pw_shell);
            return PathBuf::from(OsStr::from_bytes(s.to_bytes()));
        }
    }
    PathBuf::from("/bin/zsh")
}

/// Whether this process may enter the folder `path` (search permission): a folder it may not
/// enter is no place to start a shell.
pub fn can_enter(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
    // SAFETY: access reads the NUL-terminated path, which lives until the call returns.
    unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 }
}

/// The name of this computer (gethostname), as a shell here names it in OSC 7; empty when
/// it cannot be read.
pub fn host_name() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: gethostname writes at most `len` bytes into the buffer on the stack.
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return String::new();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// FR-AG-13: a plain file of this user, of at most `most` bytes: no link is followed, and what is
/// not a plain file (a FIFO would hold the reader for ever) is not read; checked on the file opened,
/// not on its name, so it cannot be swapped in between.
pub fn read_own(path: &Path, most: u64) -> Option<Vec<u8>> {
    use std::io::Read as _;
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    // SAFETY: geteuid takes nothing and cannot fail.
    let me = unsafe { libc::geteuid() };
    if !meta.file_type().is_file() || meta.uid() != me || meta.len() > most {
        return None;
    }
    let mut out = Vec::new();
    file.take(most + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= most).then_some(out)
}

/// A moment as the clock on the wall shows it here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

/// `unix` seconds in the time zone of this Mac.
pub fn local_time(unix: u64) -> Option<LocalTime> {
    let t = libc::time_t::try_from(unix).ok()?;
    // SAFETY: tm is plain data; localtime_r writes it and keeps no pointer.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return None;
        }
        Some(LocalTime {
            year: tm.tm_year + 1900,
            month: tm.tm_mon as u32 + 1,
            day: tm.tm_mday as u32,
            hour: tm.tm_hour as u32,
            minute: tm.tm_min as u32,
        })
    }
}

/// `unix` seconds as a message says them at `now`: "19:00" today, "27 Dec 15:00" on another day.
pub fn when(unix: u64, now: u64) -> String {
    match day_and_clock(unix, now) {
        (day, clock) if day.is_empty() => clock,
        (day, clock) => format!("{day} {clock}"),
    }
}

/// The same where there is little room: "19:00" today, "27 Dec" on another day.
pub fn when_short(unix: u64, now: u64) -> String {
    let (day, clock) = day_and_clock(unix, now);
    if day.is_empty() { clock } else { day }
}

/// The day, "" for today, and the time.
fn day_and_clock(unix: u64, now: u64) -> (String, String) {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let Some(t) = local_time(unix) else { return Default::default() };
    let today = local_time(now).is_some_and(|n| (n.year, n.month, n.day) == (t.year, t.month, t.day));
    let day = if today { String::new() } else { format!("{} {}", t.day, MONTHS[(t.month as usize - 1) % 12]) };
    (day, format!("{:02}:{:02}", t.hour, t.minute))
}

/// Keeps `path` (a folder with all in it) out of Time Machine: the mark
/// `CSBackupSetItemExcluded` leaves, a property list holding "com.apple.backupd".
pub fn exclude_from_backup(path: &Path) -> io::Result<()> {
    const NAME: &CStr = c"com.apple.metadata:com_apple_backup_excludeItem";
    // A binary property list of one string: its header, the string (17 characters), the offset
    // of the one object, the trailer (sizes of 1, one object, the table at byte 28).
    let mut plist = b"bplist00\x5f\x10\x11com.apple.backupd\x08".to_vec();
    plist.extend([0, 0, 0, 0, 0, 0, 1, 1]);
    for v in [1u64, 0, 28] {
        plist.extend(v.to_be_bytes());
    }
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;
    // SAFETY: both strings end in NUL and the value is `plist.len()` bytes; nothing is kept.
    cvt(unsafe { libc::setxattr(path.as_ptr(), NAME.as_ptr(), plist.as_ptr().cast(), plist.len(), 0, 0) }).map(drop)
}

/// Home directory of the user.
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// The file is on its disk, past the disk's own cache (`sync_all`: `F_FULLFSYNC`). Only the file
/// systems of the Mac know that request: elsewhere (a network disk) a plain `fsync`, as SQLite does.
pub fn sync_file(file: &File) -> io::Result<()> {
    match file.sync_all() {
        Err(e) if matches!(e.raw_os_error(), Some(libc::ENOTSUP | libc::ENOTTY | libc::EINVAL)) => {
            // SAFETY: fsync takes the descriptor of an open file.
            cvt(unsafe { libc::fsync(file.as_raw_fd()) }).map(drop)
        }
        done => done,
    }
}

/// How many descriptors this process may have open; macOS gives 256 to an app and to what it starts.
pub fn descriptor_limit() -> u64 {
    let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit writes one rlimit into a local of that type.
    match cvt(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut l) }) {
        Ok(_) => l.rlim_cur,
        Err(_) => 256,
    }
}

/// FR-WIN-6: tells which files were written, put another over or removed. The kernel tells it
/// (kqueue, EVFILT_VNODE): nothing is polled, and a file nobody touches costs nothing. `fd` is
/// readable while there is news, so another poll can wait for it.
pub struct FileWatch {
    queue: OwnedFd,
}

/// A file under watch until it is dropped. Opened for events only (O_EVTONLY): its disk can be
/// ejected meanwhile.
#[derive(Debug)]
pub struct Watched {
    file: File,
}

impl FileWatch {
    pub fn new() -> io::Result<FileWatch> {
        // SAFETY: kqueue takes nothing and returns a new descriptor or -1; it is owned from here on.
        let queue = unsafe { OwnedFd::from_raw_fd(cvt(libc::kqueue())?) };
        set_inherited(queue.as_raw_fd(), false)?;
        Ok(FileWatch { queue })
    }

    pub fn fd(&self) -> RawFd {
        self.queue.as_raw_fd()
    }

    /// Watches the file at `path` for its next change, told once with `tag` by `next`; what comes
    /// after needs a new watch. None when there is no plain file there (a symlink is not followed,
    /// a FIFO not waited for, a file in the cloud not downloaded) or no descriptor is left.
    pub fn once(&self, path: &Path, tag: u32) -> Option<Watched> {
        use std::os::unix::fs::OpenOptionsExt as _;
        let plain = |m: &std::fs::Metadata| m.is_file() && !is_dataless(m);
        if !plain(&std::fs::symlink_metadata(path).ok()?) {
            return None;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_EVTONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()
            .filter(|f| f.metadata().is_ok_and(|m| plain(&m)))?;
        let change = libc::kevent {
            ident: file.as_raw_fd() as usize,
            filter: libc::EVFILT_VNODE,
            flags: libc::EV_ADD | libc::EV_ONESHOT,
            // Another file renamed over this one deletes it, as git does; two files swapped
            // rename it.
            fflags: libc::NOTE_DELETE | libc::NOTE_WRITE | libc::NOTE_RENAME | libc::NOTE_REVOKE,
            data: 0,
            udata: tag as usize as *mut libc::c_void,
        };
        // SAFETY: one change is read from a local of that type, no event is written; the kernel
        // only carries `udata` and never follows it.
        cvt(unsafe { libc::kevent(self.fd(), &raw const change, 1, std::ptr::null_mut(), 0, std::ptr::null()) })
            .ok()?;
        Some(Watched { file })
    }

    /// The tag of a file that changed since; None when there is no more news. Never waits.
    pub fn next(&self) -> Option<u32> {
        let now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        let mut event = std::mem::MaybeUninit::<libc::kevent>::uninit();
        // SAFETY: room for one event is given, with the count 1; the timeout is a local.
        let n =
            cvt(unsafe { libc::kevent(self.fd(), std::ptr::null(), 0, event.as_mut_ptr(), 1, &raw const now) }).ok()?;
        // SAFETY: the kernel wrote the event it counted.
        (n == 1).then(|| unsafe { event.assume_init() }.udata as usize as u32)
    }
}

impl Watched {
    /// Whether this very file is still the one at `path`. While it is watched no other file
    /// takes its number.
    pub fn is_at(&self, path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt as _;
        let (Ok(own), Ok(there)) = (self.file.metadata(), std::fs::symlink_metadata(path)) else { return false };
        (own.dev(), own.ino()) == (there.dev(), there.ino())
    }
}

/// Closes what the process got from the one that started it beyond stdin, stdout and stderr: a
/// program that lives on would hold a pipe its starter waits on, or its lock. For the start of a
/// program, before it opens anything of its own.
pub fn close_inherited() {
    let open: Vec<RawFd> = std::fs::read_dir("/dev/fd")
        .map(|d| d.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect())
        .unwrap_or_default();
    for fd in open.into_iter().filter(|&fd| fd > 2) {
        // SAFETY: nothing in this process owns a descriptor yet (see above); the one the listing
        // itself used is closed already, and closing it again fails harmlessly.
        unsafe { libc::close(fd) };
    }
}

/// Starts a new session so the process outlives the terminal that launched it.
pub fn detach_session() -> io::Result<()> {
    // SAFETY: setsid has no arguments.
    cvt(unsafe { libc::setsid() }).map(drop)
}

/// Redirects stdin to /dev/null and stdout and stderr to `log`.
pub fn redirect_stdio(log: &File) -> io::Result<()> {
    let null = File::open("/dev/null")?;
    // SAFETY: dup2 onto the standard descriptors; both sources are open files we own.
    unsafe {
        cvt(libc::dup2(null.as_raw_fd(), 0))?;
        cvt(libc::dup2(log.as_raw_fd(), 1))?;
        cvt(libc::dup2(log.as_raw_fd(), 2))?;
    }
    Ok(())
}

/// libdispatch, of libSystem: what `watch_memory_pressure` needs of it. Declared here rather than
/// taken from the dispatch2 crate, whose Objective-C side brings Foundation into fermactl, which
/// every hook of an agent starts (1.1 ms of CPU a start of 4.2, `sh` with it).
mod dispatch {
    use std::ffi::c_void;

    /// `dispatch_source_type_s`: only its address is used.
    #[repr(C)]
    pub struct SourceType {
        _private: [u8; 0],
    }

    /// `QOS_CLASS_UTILITY`.
    pub const QOS_UTILITY: isize = 0x11;
    /// `DISPATCH_MEMORYPRESSURE_WARN | DISPATCH_MEMORYPRESSURE_CRITICAL`.
    pub const PRESSURE_WARN_CRITICAL: usize = 0x2 | 0x4;

    unsafe extern "C" {
        pub static _dispatch_source_type_memorypressure: SourceType;
        pub fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
        pub fn dispatch_source_create(
            kind: *const SourceType,
            handle: usize,
            mask: usize,
            queue: *mut c_void,
        ) -> *mut c_void;
        pub fn dispatch_source_set_event_handler_f(source: *mut c_void, handler: extern "C" fn(*mut c_void));
        pub fn dispatch_resume(object: *mut c_void);
    }
}

/// Calls `hook` (on a background queue) when the system reports memory pressure
/// at the warning or critical level (docs/architecture.md, section 4.6). Once per
/// process; later calls are ignored. Whether this call started watching (libdispatch gave
/// it a source).
pub fn watch_memory_pressure(hook: Box<dyn Fn() + Send + Sync>) -> bool {
    static HOOK: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();
    extern "C" fn fire(_ctx: *mut std::ffi::c_void) {
        if let Some(h) = HOOK.get() {
            h();
        }
    }
    if HOOK.set(hook).is_err() {
        return false;
    }
    // SAFETY: a global queue of a QoS class exists for the life of the process and is never
    // released; flags are reserved and must be 0.
    let queue = unsafe { dispatch::dispatch_get_global_queue(dispatch::QOS_UTILITY, 0) };
    // SAFETY: the memory pressure source type is a static of libdispatch; handle 0 and the mask
    // are what this type expects; the queue is the global one above (not null for a QoS class).
    let source = unsafe {
        dispatch::dispatch_source_create(
            &raw const dispatch::_dispatch_source_type_memorypressure,
            0,
            dispatch::PRESSURE_WARN_CRITICAL,
            queue,
        )
    };
    if source.is_null() {
        return false;
    }
    // SAFETY: the source was just created, suspended, and is ours; the handler is a plain C
    // function, called with the source's context (null) on the queue. It is never released: it
    // lives as long as the process.
    unsafe {
        dispatch::dispatch_source_set_event_handler_f(source, fire);
        dispatch::dispatch_resume(source);
    }
    true
}

/// User id of the process on the other end of a Unix socket.
pub fn peer_uid(fd: RawFd) -> Option<u32> {
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: getpeereid writes two integers we own.
    (unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } == 0).then_some(uid)
}

pub fn current_uid() -> u32 {
    // SAFETY: getuid has no arguments and cannot fail.
    unsafe { libc::getuid() }
}

/// Size of the terminal on `fd` as (cols, rows).
pub fn terminal_size(fd: RawFd) -> Option<(u16, u16)> {
    // SAFETY: TIOCGWINSZ writes a winsize struct on the stack.
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        (libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) == 0 && ws.ws_col > 0).then_some((ws.ws_col, ws.ws_row))
    }
}

pub fn is_terminal(fd: RawFd) -> bool {
    // SAFETY: isatty only inspects the descriptor.
    unsafe { libc::isatty(fd) == 1 }
}

/// Puts a terminal into raw mode until dropped.
pub struct RawMode {
    fd: RawFd,
    saved: libc::termios,
}

impl RawMode {
    pub fn enable(fd: RawFd) -> io::Result<RawMode> {
        // SAFETY: termios is plain data filled by tcgetattr before use.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            cvt(libc::tcgetattr(fd, &mut t))?;
            let saved = t;
            libc::cfmakeraw(&mut t);
            cvt(libc::tcsetattr(fd, libc::TCSANOW, &t))?;
            Ok(RawMode { fd, saved })
        }
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        // SAFETY: restores the attributes saved by enable on the same descriptor.
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.saved);
        }
    }
}

/// When this process started (`pbi_start_tvsec` of proc_pidinfo), for start-up timing
/// that includes the loader and AppKit before `main` (NFR-PERF-8).
pub fn self_start_time() -> Option<std::time::SystemTime> {
    // SAFETY: proc_bsdinfo is plain data; proc_pidinfo writes at most the given size.
    let info = unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        let p = (&mut info as *mut libc::proc_bsdinfo).cast::<libc::c_void>();
        if libc::proc_pidinfo(libc::getpid(), libc::PROC_PIDTBSDINFO, 0, p, size) != size {
            return None;
        }
        info
    };
    let since = std::time::Duration::new(info.pbi_start_tvsec, info.pbi_start_tvusec as u32 * 1000);
    Some(std::time::UNIX_EPOCH + since)
}

/// What a session's process tree uses (FR-SES-8): CPU time of its processes so far, their
/// physical footprint now and how many there are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeUsage {
    pub cpu_ns: u64,
    pub footprint: u64,
    pub procs: u32,
}

/// Every process with its parent (macOS `proc_listallpids` and `proc_pidinfo`); one that
/// ended in between is left out.
/// Every process there is, however many (the system allows more than 8192).
fn all_processes() -> Vec<i32> {
    // SAFETY: with a null buffer proc_listallpids counts the processes; then it writes at most
    // the given number of bytes of pids.
    unsafe {
        let n = libc::proc_listallpids(std::ptr::null_mut(), 0);
        if n <= 0 {
            return Vec::new();
        }
        // Room for processes started since the count.
        let mut pids = vec![0i32; n as usize + 64];
        let bytes = (pids.len() * std::mem::size_of::<i32>()) as libc::c_int;
        let got = libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes);
        pids.truncate(usize::try_from(got).unwrap_or(0).min(pids.len()));
        pids
    }
}

fn all_parents() -> Vec<(i32, i32)> {
    // SAFETY: proc_bsdshortinfo is plain data, written at most its size.
    unsafe {
        let size = std::mem::size_of::<libc::proc_bsdshortinfo>() as libc::c_int;
        all_processes()
            .into_iter()
            .filter(|&pid| pid > 0)
            .filter_map(|pid| {
                let mut info: libc::proc_bsdshortinfo = std::mem::zeroed();
                let p = (&mut info as *mut libc::proc_bsdshortinfo).cast();
                // Argument 1: a zombie too (with 0 it is refused), so a child that ended and is
                // not yet reaped is still counted, by itself, until its time goes to its parent.
                (libc::proc_pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO, 1, p, size) == size)
                    .then_some((pid, info.pbsi_ppid as i32))
            })
            .collect()
    }
}

/// CPU time (user and system, in nanoseconds) of process `pid` and of the children it has
/// reaped, and its physical footprint. A child that ended is counted in its parent from then
/// on, so the time of a tree does not fall when one of its processes ends, and short ones
/// between two samples are counted too; a living child is counted once, by itself.
fn usage_of(pid: i32, numer: u64, denom: u64) -> Option<(u64, u64)> {
    // SAFETY: rusage_info_v2 is plain data; proc_pid_rusage writes at most its size.
    unsafe {
        let mut info: libc::rusage_info_v2 = std::mem::zeroed();
        let p = (&mut info as *mut libc::rusage_info_v2).cast::<libc::rusage_info_t>();
        if libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, p) != 0 {
            return None;
        }
        // The times are in Mach ticks (on Apple silicon not nanoseconds).
        let ticks = u128::from(info.ri_user_time)
            + u128::from(info.ri_system_time)
            + u128::from(info.ri_child_user_time)
            + u128::from(info.ri_child_system_time);
        Some(((ticks * u128::from(numer) / u128::from(denom.max(1))) as u64, info.ri_phys_footprint))
    }
}

/// `mach_timebase_info_data_t`: Mach ticks to nanoseconds (libc's is deprecated for the
/// mach2 crate, which is not needed for one call).
#[repr(C)]
struct Timebase {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    fn mach_timebase_info(info: *mut Timebase) -> libc::c_int;
}

/// FR-SES-8: what the process tree of each of `roots` (a session's shell) uses, in their
/// order: one walk of the process list for all of them. A root that ended counts nothing.
/// Children are found by parent; a process handed to launchd (a daemon) is not counted.
pub fn tree_usage(roots: &[i32]) -> Vec<TreeUsage> {
    let mut parents = all_parents();
    parents.sort_unstable_by_key(|&(_, ppid)| ppid);
    let children = |pid: i32| {
        let from = parents.partition_point(|&(_, pp)| pp < pid);
        parents[from..].iter().take_while(move |&&(_, pp)| pp == pid).map(|&(c, _)| c)
    };
    let mut base = Timebase { numer: 1, denom: 1 };
    // SAFETY: mach_timebase_info fills the struct it is given, which has its C layout.
    unsafe { mach_timebase_info(&mut base) };
    let (numer, denom) = (u64::from(base.numer), u64::from(base.denom));
    let mut stack = Vec::new();
    roots
        .iter()
        .map(|&root| {
            let mut u = TreeUsage::default();
            if root <= 0 {
                return u;
            }
            stack.clear();
            stack.push(root);
            // Bounded: a pid is visited once, and a cycle cannot be in a process tree; the cap
            // only guards a list that changed while being read.
            let mut left = parents.len() + 1;
            while let Some(pid) = stack.pop() {
                if left == 0 {
                    break;
                }
                left -= 1;
                if let Some((cpu, bytes)) = usage_of(pid, numer, denom) {
                    u.cpu_ns += cpu;
                    u.footprint += bytes;
                    u.procs += 1;
                }
                stack.extend(children(pid).filter(|&c| c != pid));
            }
            u
        })
        .collect()
}

/// Physical footprint of this process in bytes, as Activity Monitor shows it
/// (`ri_phys_footprint` of proc_pid_rusage).
pub fn self_footprint() -> u64 {
    // SAFETY: rusage_info_v2 is plain data; proc_pid_rusage writes at most its size.
    unsafe {
        let mut info: libc::rusage_info_v2 = std::mem::zeroed();
        let p = (&mut info as *mut libc::rusage_info_v2).cast::<libc::rusage_info_t>();
        if libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V2, p) == 0 { info.ri_phys_footprint } else { 0 }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_time_of_today_is_told_without_the_day() {
        // FR-AG-17, FR-AG-19. Noon of some day here, whatever the time zone.
        let noon = (0..48).map(|h| 1_798_000_000 + h * 1800).find(|&t| local_time(t).is_some_and(|t| t.hour == 12));
        let noon = noon.unwrap();
        let clock = local_time(noon).map(|t| format!("12:{:02}", t.minute)).unwrap();
        assert_eq!(when(noon, noon - 3600), clock);
        let tomorrow = when(noon, noon - 24 * 3600);
        let day = tomorrow.strip_suffix(&format!(" {clock}")).unwrap();
        assert_eq!((when_short(noon, noon - 3600), when_short(noon, noon - 24 * 3600)), (clock.clone(), day.into()));
        assert!(tomorrow.ends_with(&format!(" Dec {clock}")), "{tomorrow}");
    }

    #[test]
    fn a_watched_file_tells_of_its_next_change_once() {
        // FR-WIN-6: put another over (as git does), written in place, removed; what only looks at
        // it or works beside it tells nothing.
        let dir = std::env::temp_dir().join(format!("ferma-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (head, lock) = (dir.join("HEAD"), dir.join("HEAD.lock"));
        std::fs::write(&head, "one").unwrap();
        let w = FileWatch::new().unwrap();
        assert!(w.once(&dir.join("none"), 1).is_none() && w.once(&dir, 1).is_none(), "no plain file");
        std::os::unix::fs::symlink(&head, dir.join("link")).unwrap();
        assert!(w.once(&dir.join("link"), 1).is_none(), "a symlink is not followed");

        let file = w.once(&head, 7).unwrap();
        std::fs::read(&head).unwrap();
        std::fs::write(&lock, "two").unwrap();
        assert_eq!(w.next(), None);
        assert!(file.is_at(&head));
        std::fs::rename(&lock, &head).unwrap();
        assert_eq!((w.next(), w.next()), (Some(7), None));
        assert!(!file.is_at(&head), "another file is there now");

        let file = w.once(&head, u32::MAX).unwrap();
        std::fs::write(&head, "three").unwrap();
        std::fs::write(&head, "four").unwrap();
        assert_eq!((w.next(), w.next()), (Some(u32::MAX), None), "once, however often it is written");
        drop(file);

        let file = w.once(&head, 9).unwrap();
        std::fs::remove_file(&head).unwrap();
        assert_eq!((w.next(), w.next()), (Some(9), None));
        assert!(!file.is_at(&head));

        std::fs::write(&head, "five").unwrap();
        drop(w.once(&head, 11).unwrap());
        std::fs::remove_file(&head).unwrap();
        assert_eq!(w.next(), None, "dropped: watched no more");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_pressure_is_watched_once() {
        // libdispatch gives a source of the type declared here (not by a crate) on the global
        // queue, and a second call adds none.
        assert!(watch_memory_pressure(Box::new(|| {})));
        assert!(!watch_memory_pressure(Box::new(|| {})));
    }

    #[test]
    fn the_processes_above_say_how_they_were_started() {
        // FR-AG-11: cargo, or whatever runs the tests.
        let above = super::programs_above();
        assert!(!above.is_empty() && above[0].pid > 1 && above[0].path.is_absolute(), "{above:?}");
        assert!(!above[0].args.is_empty() && !above[0].args[0].is_empty(), "{above:?}");
        let me = std::process::id() as i32;
        let (path, args) = super::started_as(me).unwrap();
        assert_eq!(args, std::env::args().collect::<Vec<_>>());
        assert_eq!(path.file_name(), std::env::current_exe().unwrap().file_name());
        let at = super::process_started(me).unwrap();
        assert_eq!(super::process_started(me), Some(at));
        let mut child = std::process::Command::new("/bin/sleep").arg("5").spawn().unwrap();
        assert!(super::process_started(child.id() as i32).unwrap() >= at);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(super::process_started(child.id() as i32), None);
    }

    #[test]
    fn no_program_is_waited_for_without_taking_another_child() {
        // FR-SES-12: a tab asleep has pid 0, which waitpid reads as "any child of the group".
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mut none = super::Pty::closed(0);
        assert!(none.exit_code().is_none() && none.try_wait().unwrap().is_none());
        none.reap();
        assert!(child.wait().unwrap().success(), "its status is still there for its owner");
        assert!(super::session_members(0).is_empty());
        assert_eq!(super::process_cwd(0), None);
    }

    #[test]
    fn a_folder_is_kept_out_of_time_machine() {
        // D-5 of docs/design/pinned-tabs.md; tmutil is macOS's own reader of the mark.
        let dir = std::env::temp_dir().join(format!("ferma-tm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let excluded = || {
            let o = std::process::Command::new("/usr/bin/tmutil").arg("isexcluded").arg(&dir).output().unwrap();
            String::from_utf8_lossy(&o.stdout).into_owned()
        };
        let before = excluded();
        super::exclude_from_backup(&dir).unwrap();
        let after = excluded();
        // The temporary folder may be excluded as a whole: the mark itself is looked at too.
        let mark = std::process::Command::new("/usr/bin/xattr").arg(&dir).output().unwrap();
        assert!(String::from_utf8_lossy(&mark.stdout).contains("com_apple_backup_excludeItem"));
        assert!(after.contains("[Excluded]"), "before: {before} after: {after}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_moment_is_told_in_local_time() {
        let t = super::local_time(1_797_364_440).unwrap();
        let d = std::process::Command::new("/bin/date").args(["-r", "1797364440", "+%Y %m %d %H %M"]).output().unwrap();
        let want: Vec<i64> =
            String::from_utf8_lossy(&d.stdout).split_whitespace().map(|s| s.parse().unwrap()).collect();
        let got = [t.year as i64, t.month as i64, t.day as i64, t.hour as i64, t.minute as i64];
        assert_eq!(got.to_vec(), want);
    }

    #[test]
    fn a_tree_is_counted_with_its_children() {
        // FR-SES-8: the shell and what it started; CPU time grows while a child works.
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 30 & sleep 30 & i=0; while [ $i -lt 200000 ]; do i=$((i+1)); done; wait"])
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        std::thread::sleep(std::time::Duration::from_millis(300));
        let first = tree_usage(&[pid, -1, 999_999])[0];
        std::thread::sleep(std::time::Duration::from_millis(700));
        let all = tree_usage(&[pid, -1, 999_999]);
        let _ = child.kill();
        let _ = std::process::Command::new("pkill").args(["-P", &pid.to_string()]).status();
        let _ = child.wait();
        assert_eq!(all.len(), 3);
        assert!(all[0].procs >= 3, "the shell and two sleeps: {:?}", all[0]);
        assert!(all[0].footprint > 0);
        assert!(all[0].cpu_ns > first.cpu_ns, "the loop works: {first:?} then {:?}", all[0]);
        // Review: a child that ended stays counted (in its parent): the tree's time never
        // falls, also when the busy child ends and a sleep takes its place.
        let mut sh = std::process::Command::new("/bin/sh")
            .args(["-c", "sh -c 'i=0; while [ $i -lt 150000 ]; do i=$((i+1)); done'; sleep 30"])
            .spawn()
            .unwrap();
        let sh_pid = sh.id() as i32;
        let mut times = Vec::new();
        let mut still = 0;
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            let t = tree_usage(&[sh_pid])[0].cpu_ns;
            still = if times.last() == Some(&t) { still + 1 } else { 0 };
            times.push(t);
            if still >= 6 && t > 100_000_000 {
                break;
            }
        }
        let _ = std::process::Command::new("pkill").args(["-P", &sh_pid.to_string()]).status();
        let _ = sh.kill();
        let _ = sh.wait();
        assert!(times.windows(2).all(|w| w[1] >= w[0]), "never falls: {times:?}");
        assert!(still >= 6 && times.last().is_some_and(|&t| t > 100_000_000), "the loop ended counted: {times:?}");
        // Review: a parent that reaps late: the ended child, a zombie meanwhile, still counts.
        let mut late = std::process::Command::new("/usr/bin/perl")
            .args(["-e", "if (!fork) { my $i = 0; $i++ while $i < 20_000_000; exit } sleep 3; wait; sleep 30"])
            .spawn()
            .unwrap();
        let late_pid = late.id() as i32;
        let mut times = Vec::new();
        for _ in 0..70 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            times.push(tree_usage(&[late_pid])[0].cpu_ns);
        }
        let _ = late.kill();
        let _ = late.wait();
        assert!(times.windows(2).all(|w| w[1] >= w[0]), "never falls while the child is a zombie: {times:?}");
        assert!(times.last().is_some_and(|&t| t > 100_000_000), "{times:?}");
        assert_eq!(all[1], TreeUsage::default());
        assert_eq!(all[2], TreeUsage::default());
    }

    #[test]
    fn a_local_path_never_reaches_net_however_it_is_spelled() {
        // Security review: /net/<host> named straight, in another case, through .. or a
        // symlink is refused before anything there is looked at; a local path resolves.
        let d = std::env::temp_dir().join(format!("ferma-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::os::unix::fs::symlink("/net/ferma-no-such-host", d.join("link")).unwrap();
        // The check `resolve` asks before each look (a real /net is not looked at here: a look
        // would mount it): by name in any case, and by the device of a network mount.
        use std::os::unix::fs::MetadataExt;
        let stop = super::not_local();
        let here = std::fs::metadata(&d).unwrap().dev();
        for p in ["/net", "/NET/host", "/Network/Servers", "/net/host/x"] {
            assert!(stop(Path::new(p), here), "{p}");
        }
        assert!(!stop(&d.join("a"), here), "a local folder");
        for (m, dev) in super::network_mounts() {
            assert!(stop(&m.join("x"), dev), "{}", m.display());
        }
        for p in [d.join("link/x"), PathBuf::from("/tmp/../net/ferma-no-such-host"), PathBuf::from("relative")] {
            assert_eq!(super::local_path(&p), None, "{}", p.display());
        }
        assert_eq!(super::local_path(&d.join("a/../a")), std::fs::canonicalize(d.join("a")).ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_network_place_through_the_data_volume_is_not_local() {
        // Review: /System/Volumes/Data/Volumes/<share> is /Volumes/<share> (a firmlink); its
        // folder is on the local data volume, so only the name can stop the look.
        use std::os::unix::fs::MetadataExt;
        let stop = super::not_local();
        let here = std::fs::metadata("/System/Volumes/Data").map_or(0, |m| m.dev());
        for p in ["/System/Volumes/Data/net/host", "/system/volumes/data/Network/Servers"] {
            assert!(stop(Path::new(p), here), "{p}");
        }
        for (m, _) in super::network_mounts() {
            let data = PathBuf::from(format!("/System/Volumes/Data{}", m.display()));
            assert!(stop(&data.join("x"), here), "{}", data.display());
        }
        assert!(!stop(Path::new("/System/Volumes/Data/Users"), here), "a local folder there");
    }

    #[test]
    fn network_mounts_are_the_mounts_not_on_this_mac() {
        // FR-IN-11: what the window must not look into while the pointer passes over a path.
        use std::os::unix::fs::MetadataExt;
        let mounts = super::network_mounts();
        let devices: Vec<u64> = mounts.iter().map(|(_, d)| *d).collect();
        let listed = String::from_utf8(std::process::Command::new("/sbin/mount").output().unwrap().stdout).unwrap();
        // "map auto_home on /System/Volumes/Data/home (autofs, automounted, nobrowse)"
        let remote: Vec<&str> = listed
            .lines()
            .filter(|l| !l.contains(", local") && !l.contains("(local"))
            .filter_map(|l| l.split(" on ").nth(1)?.rsplit_once(" (").map(|(dir, _)| dir))
            .collect();
        assert_eq!(devices.len(), remote.len(), "{devices:?}\n{listed}");
        for dir in remote {
            // A test may look at the mount point: its device is in the list.
            let dev = std::fs::symlink_metadata(dir).unwrap().dev();
            assert!(devices.contains(&dev), "{dir}: {dev} not in {devices:?}");
            assert!(mounts.iter().any(|(m, _)| m == Path::new(dir)), "{dir} not in {mounts:?}");
        }
    }

    use super::*;
    use std::time::{Duration, Instant};

    fn read_until(p: &mut Pty, needle: &str, timeout: Duration) -> String {
        let end = Instant::now() + timeout;
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        while Instant::now() < end {
            match p.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => {
                    out.extend_from_slice(format!("<{e}>").as_bytes());
                    break;
                }
            }
            if String::from_utf8_lossy(&out).contains(needle) {
                break;
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn spec(args: &[&str]) -> SpawnSpec {
        SpawnSpec {
            program: "/bin/sh".into(),
            args: args.iter().map(OsString::from).collect(),
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
            cols: 77,
            rows: 21,
            ..SpawnSpec::default()
        }
    }

    #[test]
    fn child_sees_a_terminal_of_the_given_size() {
        let mut p = Pty::spawn(&spec(&["-c", "stty size; tty; echo done"])).unwrap();
        let out = read_until(&mut p, "done", Duration::from_secs(5));
        assert!(out.contains("21 77"), "{out:?}");
        assert!(out.contains("/dev/ttys"), "{out:?}");
    }

    #[test]
    fn child_is_session_leader_with_controlling_terminal() {
        let mut p = Pty::spawn(&spec(&["-c", "sleep 0.3; echo fg; sleep 5"])).unwrap();
        read_until(&mut p, "fg", Duration::from_secs(5));
        assert_eq!(p.foreground_group(), Some(p.pid()));
        assert_eq!(session_groups(p.pid())[0], p.pid());
        signal_group(p.pid(), Signal::Kill);
        let end = Instant::now() + Duration::from_secs(5);
        while p.try_wait().unwrap().is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(p.try_wait().unwrap().is_some());
    }

    #[test]
    fn a_program_that_is_stopped_has_not_ended() {
        // `kill -STOP`, `suspend` in a shell: asked of ends alone, macOS tells of a stop too, and
        // fermad took it for one and closed the terminal of a program that was to go on.
        let mut p = Pty::spawn(&spec(&["-c", "echo ready; read x; exit 7"])).unwrap();
        read_until(&mut p, "ready", Duration::from_secs(5));
        let pid = p.pid().to_string();
        let tell = |signal: &str| {
            assert!(std::process::Command::new("/bin/kill").args([signal, &pid]).status().unwrap().success());
        };
        let stopped = || {
            let ps = std::process::Command::new("/bin/ps").args(["-o", "stat=", "-p", &pid]).output().unwrap();
            ps.stdout.starts_with(b"T")
        };
        let until = |what: &str, done: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(5);
            while !done() {
                assert!(Instant::now() < end, "{what}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        tell("-STOP");
        until("stopped", &stopped);
        assert_eq!(p.exit_code(), None, "it is stopped");
        tell("-CONT");
        until("going on", &|| !stopped());
        assert_eq!(p.exit_code(), None, "it goes on");
        // Killed while it is stopped: an end.
        tell("-STOP");
        until("stopped again", &stopped);
        tell("-KILL");
        until("ended", &|| p.exit_code().is_some());
        assert_eq!(p.exit_code(), Some(128 + 9));
        p.reap();
    }

    #[test]
    fn closing_master_hangs_up_the_shell() {
        let mut p = Pty::spawn(&spec(&["-c", "echo ready; while :; do sleep 1; done"])).unwrap();
        read_until(&mut p, "ready", Duration::from_secs(5));
        p.close();
        let end = Instant::now() + Duration::from_secs(5);
        let mut status = None;
        while status.is_none() && Instant::now() < end {
            status = p.try_wait().unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(status.is_some(), "shell survived SIGHUP");
    }

    #[test]
    fn resize_reaches_the_child() {
        let mut p =
            Pty::spawn(&spec(&["-c", "trap 'stty size; exit' WINCH; echo ready; while :; do sleep 0.05; done"]))
                .unwrap();
        read_until(&mut p, "ready", Duration::from_secs(5));
        p.resize(100, 40).unwrap();
        let out = read_until(&mut p, "40 100", Duration::from_secs(5));
        assert!(out.contains("40 100"), "{out:?}");
    }

    #[test]
    fn a_folder_that_may_not_be_entered() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ferma-enter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(can_enter(&dir));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!can_enter(&dir));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::remove_dir(&dir).unwrap();
        assert!(!can_enter(&dir), "gone");
    }

    #[test]
    fn the_name_of_this_computer() {
        // FR-TAB-14: the name a shell here puts in OSC 7 ($HOST of zsh is gethostname too).
        let out = std::process::Command::new("/bin/hostname").output().unwrap();
        assert_eq!(host_name(), String::from_utf8_lossy(&out.stdout).trim());
        assert!(!host_name().is_empty());
    }

    #[test]
    fn cwd_and_name_of_a_process() {
        let dir = std::env::temp_dir().canonicalize().unwrap();
        let mut s = spec(&["-c", "echo ready; sleep 5"]);
        s.cwd = Some(dir.clone());
        let mut p = Pty::spawn(&s).unwrap();
        read_until(&mut p, "ready", Duration::from_secs(5));
        assert_eq!(process_cwd(p.pid()).unwrap().canonicalize().unwrap(), dir);
        assert!(process_name(p.pid()).is_some());
        signal_group(p.pid(), Signal::Kill);
    }

    #[test]
    fn temp_dir_and_shell_are_known() {
        assert!(user_temp_dir().is_absolute());
        assert!(user_shell().is_absolute());
        assert!(self_footprint() > 0);
    }

    #[test]
    fn a_program_in_the_background_has_no_input() {
        // FR-AG-11: started by a shell without job control; the one in front waits on what it got.
        use std::process::{Command, Stdio};
        let run = |stdin: Stdio| Command::new("/bin/sleep").arg("60").stdin(stdin).spawn().unwrap();
        for (stdin, none) in
            [(Stdio::null(), true), (Stdio::piped(), false), (std::fs::File::open("/dev/zero").unwrap().into(), false)]
        {
            let mut child = run(stdin);
            assert_eq!(super::has_no_input(child.id() as i32), none);
            child.kill().unwrap();
            child.wait().unwrap();
        }
        assert!(!super::has_no_input(0) && !super::has_no_input(-1));
    }
}
