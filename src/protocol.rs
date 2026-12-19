use crate::{config::Config, store::Record};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions},
    time::{sleep, timeout},
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::{Pipes::*, Threading::*},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub profile: String,
    pub profile_name: String,
    pub needs_setup: bool,
    pub current: String,
    pub available: Vec<String>,
    pub all: Vec<String>,
    pub status: String,
    pub last: Option<Record>,
    pub paused: bool,
    pub locked: bool,
    pub lock_until: i64,
    pub follows_group: Option<bool>,
    pub next_check: String,
    pub bad_limit: u32,
    pub failed: u32,
    pub recommendation: String,
    pub quality: std::collections::BTreeMap<String, u32>,
    pub comparison: crate::protection::Comparison,
    pub due: i64,
    pub issue: String,
    pub busy: bool,
    pub level: usize,
    pub revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Request {
    Scoped {
        target: crate::config::Clash,
        action: Box<Request>,
    },
    Read,
    Measure,
    Pause(bool),
    Lock(bool),
    LockFor(u32),
    Switch {
        from: String,
        to: String,
    },
    Save {
        old: Box<Config>,
        new: Box<Config>,
    },
}
impl Request {
    pub fn locks(&self) -> bool {
        if let Self::Scoped { action, .. } = self {
            return action.locks();
        }
        matches!(self, Self::Lock(true) | Self::LockFor(15 | 30 | 60))
    }
}
#[derive(Serialize, Deserialize)]
pub struct Response {
    pub state: Snapshot,
    pub reply: String,
    pub ok: bool,
}

fn pipe_path(home: &Path) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for x in home.to_string_lossy().to_lowercase().bytes() {
        hash = (hash ^ u64::from(x)).wrapping_mul(0x100000001b3);
    }
    format!(r"\\.\pipe\ClashNodeWatch-{hash:016x}")
}
fn verify(stream: &impl AsRawHandle, local: &Path, server: bool) -> Result<()> {
    let mut pid = 0u32;
    let mut buf = [0u16; 32768];
    let mut len = buf.len() as u32;
    unsafe {
        let ok = if server {
            GetNamedPipeClientProcessId(stream.as_raw_handle(), &mut pid)
        } else {
            GetNamedPipeServerProcessId(stream.as_raw_handle(), &mut pid)
        };
        ensure!(ok != 0 && pid > 0, "无法识别本机连接");
        let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        ensure!(!proc.is_null(), "无法读取对端进程");
        let queried = QueryFullProcessImageNameW(proc, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(proc);
        ensure!(queried != 0, "无法读取对端路径");
    }
    let actual = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
    let expected = local.join(if server {
        "ClashNodeWatchUI.exe"
    } else {
        "ClashNodeWatchRust.exe"
    });
    ensure!(
        actual.canonicalize()? == expected.canonicalize()?,
        "管理进程不匹配"
    );
    Ok(())
}

pub async fn send<T: Serialize>(io: &mut (impl AsyncWrite + Unpin), value: &T) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() <= 262144, "消息过大");
    io.write_u32(bytes.len() as u32).await?;
    io.write_all(&bytes).await?;
    io.flush().await?;
    Ok(())
}
pub async fn receive<T: DeserializeOwned>(io: &mut (impl AsyncRead + Unpin)) -> Result<T> {
    let n = io.read_u32().await? as usize;
    ensure!(n <= 262144, "消息过大");
    let mut data = vec![0; n];
    io.read_exact(&mut data).await?;
    Ok(serde_json::from_slice(&data)?)
}
pub fn listen(home: &Path) -> Result<NamedPipeServer> {
    Ok(ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(pipe_path(home))?)
}
pub async fn accept(home: &Path, pipe: &mut NamedPipeServer) -> Result<Request> {
    pipe.connect().await?;
    verify(pipe, home, true)?;
    timeout(Duration::from_secs(2), receive(pipe)).await?
}
pub async fn client(home: &Path, req: &Request) -> Result<Response> {
    timeout(Duration::from_secs(28), async {
        let mut attempts = 0;
        let mut pipe = loop {
            match ClientOptions::new().open(pipe_path(home)) {
                Err(e) if e.raw_os_error() == Some(231) && attempts < 30 => {
                    attempts += 1;
                    sleep(Duration::from_millis(35)).await;
                }
                other => break other.context("监测端未连接")?,
            }
        };
        verify(&pipe, home, false)?;
        send(&mut pipe, req).await?;
        let response = receive(&mut pipe).await?;
        let _ = pipe.write_u8(1).await;
        Ok(response)
    })
    .await
    .context("请求超时，操作结果待确认")?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn framed_request() {
        let (mut a, mut b) = tokio::io::duplex(256);
        send(&mut a, &Request::Lock(true)).await.unwrap();
        assert!(matches!(
            receive::<Request>(&mut b).await.unwrap(),
            Request::Lock(true)
        ));
        a.write_u32(500000).await.unwrap();
        assert!(receive::<Request>(&mut b).await.is_err());
    }
}
