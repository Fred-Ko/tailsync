//! 엔진, 초대 및 파일 전송에서 공유하는 길이 제한 JSON 프레임.
use anyhow::{Result, bail, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{Read, Write},
    time::Duration,
};

const MAX_CONTROL: usize = 8 << 20;

pub(crate) fn send_json<W: Write, T: Serialize + ?Sized>(io: &mut W, v: &T) -> Result<()> {
    // A single write keeps small control frames in the same TLS record.
    let mut bytes = Vec::with_capacity(128);
    bytes.extend_from_slice(&[0; 4]);
    serde_json::to_writer(&mut bytes, v)?;
    let len = bytes.len() - 4;
    ensure!(len <= MAX_CONTROL, "control limit exceeded");
    bytes[..4].copy_from_slice(&(len as u32).to_be_bytes());
    io.write_all(&bytes)?;
    io.flush()?;
    Ok(())
}

pub(crate) fn number<R: Read>(io: &mut R) -> Result<u32> {
    let mut b = [0; 4];
    io.read_exact(&mut b)?;
    Ok(u32::from_be_bytes(b))
}

pub(crate) fn read_json<R: Read, T: DeserializeOwned>(io: &mut R) -> Result<T> {
    let len = number(io)? as usize;
    read_frame(io, len)
}

fn read_frame<R: Read, T: DeserializeOwned>(io: &mut R, len: usize) -> Result<T> {
    ensure!(len <= MAX_CONTROL, "invalid control size");
    let mut bytes = vec![0; len];
    io.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

// Heartbeats are valid only where a peer is expected to be doing local
// disk work. They never acknowledge a revision or extend a data frame.
pub(crate) fn response<T: DeserializeOwned>(io: &mut impl Read) -> Result<T> {
    for _ in 0..3600 {
        let len = number(io)? as usize;
        if len != 0 {
            return read_frame(io, len);
        }
    }
    bail!("peer disk operation stalled")
}

pub(crate) fn disk_work<T: Send>(
    io: &mut impl Write,
    slow: bool,
    work: impl FnOnce() -> Result<T> + Send,
) -> Result<T> {
    if !slow {
        return work();
    }
    std::thread::scope(|scope| {
        let (tx, rx) = crossbeam_channel::bounded(1);
        scope.spawn(move || {
            let _ = tx.send(work());
        });
        loop {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(result) => return result,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    bail!("disk worker ended")
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    io.write_all(&0u32.to_be_bytes())?;
                    io.flush()?;
                }
            }
        }
    })
}
