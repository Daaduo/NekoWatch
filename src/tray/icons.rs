//! Load the optical sizes from the approved ICO files, including the 16 px
//! and 20 px variants. The taskbar and app can use different Windows themes.
use super::{Health, wide};
use anyhow::{Result, ensure};
use std::ptr::{copy_nonoverlapping, null_mut};
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS, System::Registry::*, UI::WindowsAndMessaging::*,
};

const BRAND: &[u8] = include_bytes!("../../assets/brand/NekoWatch.ico");
pub const SIZES: [u32; 5] = [16, 20, 24, 32, 48];

pub fn dark_theme(setting: &str) -> Option<bool> {
    let mut value = 0u32;
    let mut bytes = 4u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide(setting).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut bytes,
        )
    };
    (code == ERROR_SUCCESS && bytes == 4).then_some(value == 0)
}

pub fn taskbar_dark() -> bool {
    dark_theme("SystemUsesLightTheme").unwrap_or(true)
}

impl Health {
    const ALL: [Self; 6] = [
        Self::Good,
        Self::Attention,
        Self::Fault,
        Self::Paused,
        Self::Locked,
        Self::Starting,
    ];
    fn asset(self, dark: bool) -> &'static [u8] {
        macro_rules! tray {
            ($name:literal, $theme:literal) => {
                include_bytes!(concat!(
                    "../../assets/brand/tray/",
                    $theme,
                    "/",
                    $name,
                    "/",
                    $name,
                    "-",
                    $theme,
                    ".ico"
                ))
            };
            ($name:literal) => {
                if dark {
                    tray!($name, "dark")
                } else {
                    tray!($name, "light")
                }
            };
        }
        match self {
            Self::Good => tray!("good"),
            Self::Attention => tray!("attention"),
            Self::Fault => tray!("fault"),
            Self::Paused => tray!("paused"),
            Self::Locked => tray!("locked"),
            Self::Starting => tray!("starting"),
        }
    }
}

// CreateIconFromResourceEx consumes one RT_ICON payload, not an ICO directory.
fn frame(file: &[u8], size: usize) -> Option<&[u8]> {
    if file.get(..4)? != [0, 0, 1, 0] {
        return None;
    }
    let count = u16::from_le_bytes(file.get(4..6)?.try_into().ok()?) as usize;
    let entry = file
        .get(6..6 + count * 16)?
        .as_chunks::<16>()
        .0
        .iter()
        .find(|e| e[0] as usize == size && e[1] as usize == size)?;
    let start = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
    let len = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
    file.get(start..start.checked_add(len)?)
}

struct Icon(HICON);
impl Icon {
    fn load(file: &[u8], size: usize) -> Result<Self> {
        let data = frame(file, size).ok_or_else(|| anyhow::anyhow!("缺少 {size} px 图标"))?;
        ensure!(data.len() >= 40, "图标数据不完整");
        // Windows requires a DWORD-aligned buffer. ICO offsets need not be aligned.
        let mut words = vec![0u32; data.len().div_ceil(4)];
        let handle = unsafe {
            copy_nonoverlapping(data.as_ptr(), words.as_mut_ptr().cast(), data.len());
            CreateIconFromResourceEx(
                words.as_ptr().cast(),
                data.len() as u32,
                1,
                0x00030000,
                size as i32,
                size as i32,
                LR_DEFAULTCOLOR,
            )
        };
        ensure!(!handle.is_null(), "无法载入 {size} px 图标");
        Ok(Self(handle))
    }
}
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.0);
        }
    }
}

pub struct Icons {
    pub size: usize,
    pub dark: bool,
    states: Vec<Icon>,
    fixed: Icon,
    notice: Icon,
    warning: Icon,
}
impl Icons {
    pub fn new(size: usize, dark: bool) -> Result<Self> {
        let states = Health::ALL
            .into_iter()
            .map(|h| Icon::load(h.asset(dark), size))
            .collect::<Result<_>>()?;
        Ok(Self {
            size,
            dark,
            states,
            fixed: Icon::load(BRAND, size)?,
            notice: Icon::load(BRAND, 48)?,
            warning: Icon::load(Health::Fault.asset(dark), 48)?,
        })
    }
    pub fn tray(&self, health: Health, dynamic: bool) -> HICON {
        if dynamic {
            self.states[health as usize].0
        } else {
            self.fixed.0
        }
    }
    pub fn balloon(&self, warning: bool) -> HICON {
        if warning {
            self.warning.0
        } else {
            self.notice.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_loads_every_state_theme_and_size() {
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("../../assets/brand/brand.json")).unwrap();
        for size in SIZES.map(|s| s as usize) {
            for dark in [false, true] {
                let icons = Icons::new(size, dark).unwrap();
                for (slot, h) in Health::ALL.into_iter().enumerate() {
                    assert_eq!(slot, h as usize);
                    let meta = &manifest["tray"][format!("{h:?}")];
                    assert_eq!(meta["label"], h.label());
                    let theme = if dark { "dark" } else { "light" };
                    let path = meta[theme]["ico"].as_str().unwrap();
                    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("assets/brand")
                        .join(path);
                    assert_eq!(std::fs::read(file).unwrap(), h.asset(dark));
                    assert_eq!(icons.tray(h, true), icons.states[slot].0);
                    assert_eq!(icons.tray(h, false), icons.fixed.0);
                    assert_ne!(icons.tray(h, false), icons.tray(h, true));
                }
                assert_ne!(icons.balloon(true), icons.balloon(false));
            }
        }
        assert!(frame(&BRAND[..15], 16).is_none());
        assert!(frame(BRAND, 17).is_none());
    }
}
