use std::io::{Read, Write};

use crate::error::ProtocolError;

/// Maximum classic packet frame payload size (2 bytes `u16` length limit minus safety bound).
pub const MAX_FRAME_LEN: usize = 65_535;

/// Reads one classic TCP frame: `[u16 LE length][payload]` (no Adler-32 in 7.72).
pub fn read_frame(reader: &mut impl Read) -> Result<Vec<u8>, ProtocolError> {
    let mut len_buf = [0u8; 2];
    reader.read_exact(&mut len_buf)?;
    let len = u16::from_le_bytes(len_buf) as usize;
    if len == 0 {
        return Err(ProtocolError::InvalidPacketLength(0));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    Ok(payload)
}

/// Writes one classic TCP frame: `[u16 LE length][payload]` and flushes.
pub fn write_frame(writer: &mut impl Write, payload: &[u8]) -> Result<(), ProtocolError> {
    if payload.is_empty() || payload.len() > MAX_FRAME_LEN {
        return Err(ProtocolError::InvalidPacketLength(payload.len()));
    }
    let len = (payload.len() as u16).to_le_bytes();
    writer.write_all(&len)?;
    writer.write_all(payload)?;
    writer.flush()?;
    Ok(())
}
