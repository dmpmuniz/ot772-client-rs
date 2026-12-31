use std::collections::VecDeque;
use std::io::{self, Read};
use std::net::TcpStream;
use std::time::Duration;

/// Maximum number of recent RX/TX packet headers retained when diagnostic tracing is enabled
/// (extends the 10-entry RX ring buffer at `DAT_005c0d8c` / `DAT_005c4514` in `7.72/Tibia.exe`).
pub const PACKET_TRACE_CAPACITY: usize = 64;

/// Direction of a traced packet header/opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketDirection {
    Rx,
    Tx,
}

/// Diagnostic entry recording one RX or TX packet header/opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketTraceEntry {
    pub direction: PacketDirection,
    pub opcode: u8,
    pub payload_len: usize,
}

use crate::codec::{ItemMetaLookup, Position};
use crate::crypto::{RsaPublicKey, XteaKey};
use crate::error::ProtocolError;
use crate::framing::{read_frame, write_frame};
use crate::game::{
    ClientMessage, GameLoginRequest, ServerMessage, decode_server_packet,
};
use crate::login::{LoginRequest, LoginResponse};
use crate::profile::{CryptoMode, ProtocolFeatures, ProtocolProfile};

/// Short-lived Login Server TCP client (port 7171).
pub struct LoginClient;

impl LoginClient {
    #[allow(clippy::too_many_arguments)]
    pub fn authenticate(
        addr: &str,
        profile: &dyn ProtocolProfile,
        rsa: &RsaPublicKey,
        dat_sig: u32,
        spr_sig: u32,
        pic_sig: u32,
        account_number: u32,
        password: &str,
    ) -> Result<LoginResponse, ProtocolError> {
        let mut stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        stream.set_nodelay(true)?;

        let xtea_key = XteaKey::random();
        let req = LoginRequest {
            os_type: profile.os_type(),
            client_version: profile.client_version(),
            dat_signature: dat_sig,
            spr_signature: spr_sig,
            pic_signature: pic_sig,
            xtea_key,
            account_number,
            password: password.to_owned(),
        };

        let payload = match profile.crypto_mode() {
            CryptoMode::Plaintext => req.encode_plaintext(),
            CryptoMode::RsaXtea => req.encode(rsa)?,
        };
        write_frame(&mut stream, &payload)?;

        let raw_resp = read_frame(&mut stream)?;
        let resp_payload = match profile.crypto_mode() {
            CryptoMode::Plaintext => raw_resp,
            CryptoMode::RsaXtea => xtea_key.unwrap_packet(&raw_resp)?,
        };
        LoginResponse::decode(&resp_payload)
    }
}

/// Persistent Game Server TCP connection (port 7172).
pub struct GameClient {
    stream: TcpStream,
    xtea_key: Option<XteaKey>,
    features: ProtocolFeatures,
    current_pos: Position,
    packet_trace: Option<VecDeque<PacketTraceEntry>>,
    rx_buf: Vec<u8>,
}

impl GameClient {
    pub fn connect(
        addr: &str,
        profile: &dyn ProtocolProfile,
        rsa: &RsaPublicKey,
        account_number: u32,
        character_name: &str,
        password: &str,
        gamemaster: bool,
    ) -> Result<Self, ProtocolError> {
        let mut stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        stream.set_nodelay(true)?;

        let xtea_key = XteaKey::random();
        let req = GameLoginRequest {
            os_type: profile.os_type(),
            client_version: profile.client_version(),
            xtea_key,
            gamemaster,
            account_number,
            character_name: character_name.to_owned(),
            password: password.to_owned(),
        };
        let payload = match profile.crypto_mode() {
            CryptoMode::Plaintext => req.encode_plaintext(),
            CryptoMode::RsaXtea => req.encode(rsa, profile.game_login_mode())?,
        };
        write_frame(&mut stream, &payload)?;

        let crypto_key = match profile.crypto_mode() {
            CryptoMode::Plaintext => None,
            CryptoMode::RsaXtea => Some(xtea_key),
        };

        Ok(Self {
            stream,
            xtea_key: crypto_key,
            features: profile.features(),
            current_pos: Position::default(),
            packet_trace: None,
            rx_buf: Vec::new(),
        })
    }

    /// Enables or disables the optional 64-entry RX/TX diagnostic packet ring buffer.
    pub fn enable_packet_trace(&mut self, enabled: bool) {
        if enabled {
            if self.packet_trace.is_none() {
                self.packet_trace = Some(VecDeque::with_capacity(PACKET_TRACE_CAPACITY));
            }
        } else {
            self.packet_trace = None;
        }
    }

    /// Returns the diagnostic RX/TX packet ring buffer when tracing is enabled.
    #[must_use]
    pub fn packet_trace(&self) -> Option<&VecDeque<PacketTraceEntry>> {
        self.packet_trace.as_ref()
    }

    /// Clears recorded entries in the diagnostic ring buffer without disabling it.
    pub fn clear_packet_trace(&mut self) {
        if let Some(trace) = &mut self.packet_trace {
            trace.clear();
        }
    }

    fn record_trace(&mut self, direction: PacketDirection, payload: &[u8]) {
        if let Some(trace) = &mut self.packet_trace {
            if trace.len() == PACKET_TRACE_CAPACITY {
                trace.pop_front();
            }
            trace.push_back(PacketTraceEntry {
                direction,
                opcode: payload.first().copied().unwrap_or(0),
                payload_len: payload.len(),
            });
        }
    }

    /// Sets read timeout (useful for blocking poll loops or shutdown).
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> Result<(), ProtocolError> {
        self.stream.set_read_timeout(timeout)?;
        Ok(())
    }

    /// Switches the underlying TCP stream between blocking and non-blocking mode.
    ///
    /// When non-blocking is enabled, use [`Self::try_recv_messages`] so partially
    /// received frames are buffered cleanly across `WouldBlock` boundaries.
    pub fn set_nonblocking(&self, nonblocking: bool) -> Result<(), ProtocolError> {
        self.stream.set_nonblocking(nonblocking)?;
        Ok(())
    }

    /// Encodes and sends one client message.
    pub fn send(&mut self, msg: &ClientMessage) -> Result<(), ProtocolError> {
        let payload = msg.encode();
        self.record_trace(PacketDirection::Tx, &payload);
        let frame = match &self.xtea_key {
            Some(key) => key.wrap_packet(&payload),
            None => payload,
        };
        write_frame(&mut self.stream, &frame)
    }

    /// Pulls any immediately available bytes from the socket into `rx_buf` and returns
    /// one complete framed payload when available, or `Ok(None)` if incomplete (`WouldBlock`).
    fn try_read_frame_buffered(&mut self) -> Result<Option<Vec<u8>>, ProtocolError> {
        let mut scratch = [0u8; 4096];
        loop {
            if self.rx_buf.len() >= 2 {
                let len = u16::from_le_bytes([self.rx_buf[0], self.rx_buf[1]]) as usize;
                if len == 0 {
                    return Err(ProtocolError::InvalidPacketLength(0));
                }
                if self.rx_buf.len() >= 2 + len {
                    let payload = self.rx_buf[2..2 + len].to_vec();
                    self.rx_buf.drain(..2 + len);
                    return Ok(Some(payload));
                }
            }

            match self.stream.read(&mut scratch) {
                Ok(0) => {
                    return Err(ProtocolError::Io(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "connection closed by peer",
                    )));
                }
                Ok(n) => {
                    self.rx_buf.extend_from_slice(&scratch[..n]);
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                    return Ok(None);
                }
                Err(e) => return Err(ProtocolError::Io(e)),
            }
        }
    }

    /// Non-blocking receive: buffers partial TCP frames across `WouldBlock` reads
    /// and returns `Ok(Some(messages))` once a full frame has arrived.
    pub fn try_recv_messages(
        &mut self,
        meta: &dyn ItemMetaLookup,
    ) -> Result<Option<Vec<ServerMessage>>, ProtocolError> {
        let Some(raw) = self.try_read_frame_buffered()? else {
            return Ok(None);
        };
        let payload = match &self.xtea_key {
            Some(key) => key.unwrap_packet(&raw)?,
            None => raw,
        };
        self.record_trace(PacketDirection::Rx, &payload);
        decode_server_packet(&payload, self.features, meta, &mut self.current_pos).map(Some)
    }

    /// Receives and decodes the next game packet into one or more [`ServerMessage`] values.
    pub fn recv_messages(
        &mut self,
        meta: &dyn ItemMetaLookup,
    ) -> Result<Vec<ServerMessage>, ProtocolError> {
        let raw = if self.rx_buf.is_empty() {
            read_frame(&mut self.stream)?
        } else {
            loop {
                if self.rx_buf.len() >= 2 {
                    let len = u16::from_le_bytes([self.rx_buf[0], self.rx_buf[1]]) as usize;
                    if len == 0 {
                        return Err(ProtocolError::InvalidPacketLength(0));
                    }
                    if self.rx_buf.len() >= 2 + len {
                        let payload = self.rx_buf[2..2 + len].to_vec();
                        self.rx_buf.drain(..2 + len);
                        break payload;
                    }
                }
                let mut scratch = [0u8; 4096];
                let n = self.stream.read(&mut scratch)?;
                if n == 0 {
                    return Err(ProtocolError::Io(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "connection closed by peer",
                    )));
                }
                self.rx_buf.extend_from_slice(&scratch[..n]);
            }
        };
        let payload = match &self.xtea_key {
            Some(key) => key.unwrap_packet(&raw)?,
            None => raw,
        };
        self.record_trace(PacketDirection::Rx, &payload);
        decode_server_packet(&payload, self.features, meta, &mut self.current_pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::NoExtraByteLookup;
    use crate::profile::Profile760;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn nonblocking_recv_buffers_split_frames() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let client_stream = TcpStream::connect(addr).unwrap();
        let (mut server_stream, _) = listener.accept().unwrap();

        client_stream.set_nonblocking(true).unwrap();
        let mut client = GameClient {
            stream: client_stream,
            xtea_key: None,
            features: Profile760.features(),
            current_pos: Position::default(),
            packet_trace: None,
            rx_buf: Vec::new(),
        };

        // Initially no data -> Ok(None).
        assert!(client.try_recv_messages(&NoExtraByteLookup).unwrap().is_none());

        // Send only 1 byte of the 2-byte length header for a 1-byte Ping (0x1E) frame.
        server_stream.write_all(&[0x01]).unwrap();
        server_stream.flush().unwrap();
        std::thread::sleep(Duration::from_millis(10));
        assert!(client.try_recv_messages(&NoExtraByteLookup).unwrap().is_none());

        // Send second length byte, still missing payload.
        server_stream.write_all(&[0x00]).unwrap();
        server_stream.flush().unwrap();
        std::thread::sleep(Duration::from_millis(10));
        assert!(client.try_recv_messages(&NoExtraByteLookup).unwrap().is_none());

        // Send payload byte -> complete Ping message decoded cleanly.
        server_stream.write_all(&[0x1E]).unwrap();
        server_stream.flush().unwrap();
        std::thread::sleep(Duration::from_millis(10));
        let msgs = client
            .try_recv_messages(&NoExtraByteLookup)
            .unwrap()
            .expect("expected complete Ping frame");
        assert_eq!(msgs.len(), 1);
        assert!(matches!(msgs[0], ServerMessage::Ping));
    }
}
