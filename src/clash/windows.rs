//! Local process metadata and controller ownership. Never invoke a shell or log arguments.
use std::{ffi::OsString, net::SocketAddr, os::windows::ffi::OsStringExt, path::PathBuf};
use windows_sys::{
    Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation},
    Win32::{
        Foundation::{
            CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
            UNICODE_STRING,
        },
        NetworkManagement::IpHelper::*,
        Networking::WinSock::{AF_INET, AF_INET6},
        System::{Diagnostics::ToolHelp::*, Threading::*},
        UI::Shell::CommandLineToArgvW,
    },
};

pub(super) fn core(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".exe") else {
        return false;
    };
    let stem = [
        "-x86_64-pc-windows-msvc",
        "-x86_64-pc-windows-gnu",
        "-aarch64-pc-windows-msvc",
    ]
    .iter()
    .find_map(|target| stem.strip_suffix(target))
    .unwrap_or(stem);
    matches!(
        stem,
        "verge-mihomo"
            | "verge-mihomo-alpha"
            | "verge-mihomo-beta"
            | "mihomo"
            | "mihomo-alpha"
            | "mihomo-beta"
            | "clash"
            | "clash-meta"
            | "clash.meta"
            | "clash-premium"
            | "verge-clash"
            | "verge-clash-meta"
            | "verge-clash-premium"
            | "clash-meta-alpha"
    )
}

pub(super) fn processes() -> Vec<(u32, String)> {
    let mut result = Vec::new();
    // Toolhelp also works for service-mode cores even when OpenProcess is denied.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return result;
        }
        let mut item = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut item);
        while more != 0 {
            let end = item
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(item.szExeFile.len());
            let name = String::from_utf16_lossy(&item.szExeFile[..end]).to_ascii_lowercase();
            if core(&name)
                || matches!(
                    name.as_str(),
                    "clash-verge.exe"
                        | "clash-verge-rev.exe"
                        | "clash verge.exe"
                        | "clash verge rev.exe"
                )
            {
                result.push((item.th32ProcessID, name));
            }
            more = Process32NextW(snap, &mut item);
        }
        CloseHandle(snap);
    }
    result
}

pub(super) fn core_name(pid: u32) -> Option<String> {
    processes()
        .into_iter()
        .find(|(id, name)| *id == pid && core(name))
        .map(|(_, name)| name)
}

#[derive(Default)]
pub(super) struct Paths {
    pub dirs: Vec<PathBuf>,
    pub runtime: Option<PathBuf>,
    pub pipe: Option<String>,
}
pub(super) fn paths(pid: u32, is_core: bool) -> Paths {
    let mut paths = Paths::default();
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return paths;
        }
        if is_core {
            paths = core_paths(handle);
        } else {
            let mut buf = vec![0u16; 32768];
            let mut size = buf.len() as u32;
            if QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) != 0
                && let Some(parent) =
                    PathBuf::from(OsString::from_wide(&buf[..size as usize])).parent()
            {
                paths.dirs.push(parent.to_owned());
            }
        }
        CloseHandle(handle);
    }
    paths
}

fn core_paths(handle: HANDLE) -> Paths {
    // The returned UNICODE_STRING points into our own aligned output buffer.
    let mut storage = vec![0usize; 65536 / size_of::<usize>() + 8];
    let size = std::mem::size_of_val(storage.as_slice());
    let mut used = 0;
    unsafe {
        if NtQueryInformationProcess(
            handle,
            ProcessCommandLineInformation,
            storage.as_mut_ptr().cast(),
            size as u32,
            &mut used,
        ) < 0
            || (used as usize) < size_of::<UNICODE_STRING>()
            || used as usize > size
        {
            return Paths::default();
        }
        let s = &*storage.as_ptr().cast::<UNICODE_STRING>();
        let start = (s.Buffer as usize).saturating_sub(storage.as_ptr() as usize);
        if start < size_of::<UNICODE_STRING>()
            || !start.is_multiple_of(2)
            || !s.Length.is_multiple_of(2)
            || start.saturating_add(s.Length as usize) > used as usize
        {
            return Paths::default();
        }
        let mut cmd = std::slice::from_raw_parts(s.Buffer, s.Length as usize / 2).to_vec();
        cmd.push(0);
        let mut count = 0;
        let args = CommandLineToArgvW(cmd.as_ptr(), &mut count);
        if args.is_null() {
            return Paths::default();
        }
        let mut paths = Paths::default();
        let mut flag = "";
        for &arg in std::slice::from_raw_parts(args, count as usize)
            .iter()
            .skip(1)
        {
            let mut len = 0;
            while *arg.add(len) != 0 {
                len += 1;
            }
            let val = String::from_utf16_lossy(std::slice::from_raw_parts(arg, len));
            let (key, value) = if !flag.is_empty() {
                (std::mem::take(&mut flag), val.as_str())
            } else if let Some(pair) = val.split_once('=') {
                pair
            } else {
                flag = match val.as_str() {
                    "-d" => "-d",
                    "-f" => "-f",
                    "-ext-ctl-pipe" => "-ext-ctl-pipe",
                    _ => "",
                };
                continue;
            };
            if key == "-ext-ctl-pipe" {
                paths.pipe = Some(value.to_owned());
                continue;
            }
            let path = PathBuf::from(value);
            if path.is_absolute() && !value.starts_with(['\\', '/']) {
                match key {
                    "-d" => paths.dirs.push(path),
                    "-f" => {
                        if let Some(parent) = path.parent()
                            && path.extension().is_some_and(|e| {
                                e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml")
                            })
                        {
                            paths.dirs.push(parent.to_owned());
                            paths.runtime = Some(path);
                        }
                    }
                    _ => {}
                }
            }
        }
        LocalFree(args.cast());
        paths
    }
}

// Check the *accepted connection*, not just a listener that may have changed
// between discovery and connect. No controller header is sent before this.
pub(super) fn tcp_owner(server: SocketAddr, client: SocketAddr) -> Option<u32> {
    let af = if server.is_ipv4() { AF_INET } else { AF_INET6 };
    let mut buf = vec![0u32; 1024];
    for _ in 0..4 {
        let mut bytes = (buf.len() * 4) as u32;
        let result = unsafe {
            GetExtendedTcpTable(
                buf.as_mut_ptr().cast(),
                &mut bytes,
                0,
                af.into(),
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            )
        };
        if result == ERROR_INSUFFICIENT_BUFFER && bytes <= 32 * 1024 * 1024 {
            buf.resize((bytes as usize).div_ceil(4), 0);
            continue;
        }
        if result != 0 || buf.is_empty() {
            return None;
        }
        let matches = |state, local, remote| {
            state == 5u32
                && local == u32::from(server.port().to_be())
                && remote == u32::from(client.port().to_be())
        };
        // Both MIB row types consist of DWORDs and byte arrays, aligned to a DWORD.
        let n = buf[0] as usize;
        let table = &buf[1..];
        let ptr = table.as_ptr();
        let capacity = std::mem::size_of_val(table);
        return match (server, client) {
            (SocketAddr::V4(s), SocketAddr::V4(c))
                if n <= capacity / size_of::<MIB_TCPROW_OWNER_PID>() =>
            {
                let rows =
                    unsafe { std::slice::from_raw_parts(ptr.cast::<MIB_TCPROW_OWNER_PID>(), n) };
                rows.iter()
                    .find(|r| {
                        matches(r.dwState, r.dwLocalPort, r.dwRemotePort)
                            && r.dwLocalAddr.to_ne_bytes() == s.ip().octets()
                            && r.dwRemoteAddr.to_ne_bytes() == c.ip().octets()
                    })
                    .map(|r| r.dwOwningPid)
            }
            (SocketAddr::V6(s), SocketAddr::V6(c))
                if n <= capacity / size_of::<MIB_TCP6ROW_OWNER_PID>() =>
            {
                let rows =
                    unsafe { std::slice::from_raw_parts(ptr.cast::<MIB_TCP6ROW_OWNER_PID>(), n) };
                rows.iter()
                    .find(|r| {
                        matches(r.dwState, r.dwLocalPort, r.dwRemotePort)
                            && r.ucLocalAddr == s.ip().octets()
                            && r.ucRemoteAddr == c.ip().octets()
                    })
                    .map(|r| r.dwOwningPid)
            }
            _ => None,
        };
    }
    None
}
