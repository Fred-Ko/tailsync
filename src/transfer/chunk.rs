//! 파일 조각의 형식은 송수신 양쪽에서 공유한다. 최상위 비트가 켜지면
//! 다음 값은 전송 바이트 수 대신 기존 파일에서 재사용할 조각 번호다.
use super::{BLOCK, MAX_BLOCKS};
use crate::wire::number;
use anyhow::{Result, ensure};
use std::io::{Read, Write};

const REFERENCE: u32 = 1 << 31;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Body {
    Payload(usize),
    Basis(usize),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Header {
    pub size: usize,
    pub body: Body,
    pub digest: [u8; 32],
}

impl Header {
    fn validate(size: usize, body: Body) -> Result<()> {
        ensure!((1..=BLOCK).contains(&size), "bad chunk length");
        match body {
            Body::Payload(n) => ensure!((1..=size).contains(&n), "invalid payload length"),
            Body::Basis(index) => ensure!(index < MAX_BLOCKS, "invalid chunk reference"),
        }
        Ok(())
    }

    pub(super) fn write(&self, writer: &mut impl Write) -> Result<()> {
        Self::validate(self.size, self.body)?;
        let tag = match self.body {
            Body::Payload(n) => n as u32,
            Body::Basis(index) => REFERENCE | index as u32,
        };
        writer.write_all(&(self.size as u32).to_be_bytes())?;
        writer.write_all(&tag.to_be_bytes())?;
        writer.write_all(&self.digest)?;
        Ok(())
    }

    pub(super) fn read(reader: &mut impl Read, remaining: u64) -> Result<Self> {
        let size = number(reader)? as usize;
        let tag = number(reader)?;
        ensure!(size as u64 <= remaining, "bad chunk length");
        let body = if tag & REFERENCE == 0 {
            Body::Payload(tag as usize)
        } else {
            Body::Basis((tag & !REFERENCE) as usize)
        };
        Self::validate(size, body)?;
        let mut digest = [0; 32];
        reader.read_exact(&mut digest)?;
        Ok(Self { size, body, digest })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_compressed_and_reused_chunks_keep_their_original_layout() -> Result<()> {
        for (body, tag) in [
            (Body::Payload(42), [0, 0, 0, 42]),
            (Body::Payload(11), [0, 0, 0, 11]),
            (Body::Basis(0), [128, 0, 0, 0]),
            (Body::Basis(257), [128, 0, 1, 1]),
        ] {
            let header = Header {
                size: 42,
                body,
                digest: [5; 32],
            };
            let mut wire = Vec::new();
            header.write(&mut wire)?;
            assert_eq!(wire, [&[0, 0, 0, 42][..], &tag, &[5; 32]].concat());
            assert_eq!(Header::read(&mut wire.as_slice(), 42)?, header);
            assert!(Header::read(&mut wire.as_slice(), 41).is_err());
        }
        Ok(())
    }

    #[test]
    fn bad_lengths_and_indices_are_rejected_before_reading_payloads() {
        for (size, tag) in [
            (0, 0),
            (1, 0),
            (1, 2),
            (BLOCK as u32 + 1, 1),
            (1, REFERENCE | MAX_BLOCKS as u32),
            (1, u32::MAX),
        ] {
            let input = [size.to_be_bytes(), tag.to_be_bytes()].concat();
            let error = Header::read(&mut input.as_slice(), u64::MAX).unwrap_err();
            assert!(!error.is::<std::io::Error>());
        }
    }
}
