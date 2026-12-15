use crate::paths::Paths;
use anyhow::{Result, ensure};
use std::{path::PathBuf, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::*,
};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "NodeWatch";
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    On,
    Off,
    Other,
    Legacy,
}
fn command(home: &Paths) -> String {
    format!(
        "\"{}\" --autostart",
        home.app.join("ClashNodeWatchRust.exe").display()
    )
}
fn classify(value: Option<&str>, expected: &str, legacy: bool) -> State {
    match value {
        Some(cmd) if cmd.eq_ignore_ascii_case(expected) => State::On,
        Some(_) => State::Other,
        None if legacy => State::Legacy,
        None => State::Off,
    }
}
pub fn state(home: &Paths) -> Result<State> {
    let mut buf = vec![0u16; 16384];
    let mut bytes = (buf.len() * 2) as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(KEY).as_ptr(),
            wide(NAME).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    let value = match code {
        ERROR_FILE_NOT_FOUND => None,
        ERROR_SUCCESS => Some(String::from_utf16(
            &buf[..buf.iter().position(|x| *x == 0).unwrap_or(buf.len())],
        )?),
        _ => anyhow::bail!("无法读取登录启动项 ({code})"),
    };
    let legacy = std::env::var_os("APPDATA").is_some_and(|p| {
        PathBuf::from(p)
            .join(r"Microsoft\Windows\Start Menu\Programs\Startup\ClashNodeWatch.lnk")
            .is_file()
    });
    Ok(classify(value.as_deref(), &command(home), legacy))
}
pub fn change(home: &Paths, on: bool) -> Result<()> {
    let old = state(home)?;
    ensure!(
        matches!(old, State::Off | State::On),
        "另一版本已设置登录启动，请先处理旧启动项"
    );
    if (old == State::On) == on {
        return Ok(());
    }
    let (key, name) = (wide(KEY), wide(NAME));
    let code = if on {
        ensure!(
            home.app.join("ClashNodeWatchRust.exe").is_file(),
            "找不到后台程序"
        );
        let text = wide(&command(home));
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                text.as_ptr().cast(),
                (text.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
    };
    ensure!(
        code == ERROR_SUCCESS && (state(home)? == State::On) == on,
        "登录启动项保存失败 ({code})"
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ownership_requires_exact_command() {
        let p = Paths::for_app(std::path::Path::new(r"C:\节点 管理\app"));
        let c = command(&p);
        assert_eq!(
            c,
            r#""C:\节点 管理\app\ClashNodeWatchRust.exe" --autostart"#
        );
        assert_eq!(classify(Some(&c), &c, false), State::On);
        assert_eq!(classify(None, &c, true), State::Legacy);
        assert_eq!(classify(None, &c, false), State::Off);
        assert_eq!(classify(Some("another copy"), &c, false), State::Other);
    }
}
