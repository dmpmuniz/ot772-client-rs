use thiserror::Error;

/// Errors produced by packet framing, cryptography, and protocol codecs.
#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("unexpected end of packet in {context}: needed {needed} bytes, remaining {remaining}")]
    UnexpectedEof {
        context: &'static str,
        needed: usize,
        remaining: usize,
    },

    #[error("invalid packet length {0}")]
    InvalidPacketLength(usize),

    #[error("encrypted packet length {0} is not a multiple of 8 bytes")]
    UnalignedXteaPayload(usize),

    #[error("invalid RSA block or key: {0}")]
    InvalidRsaBlock(String),

    #[error("unsupported or unknown opcode {opcode:#04x} in {context}")]
    UnsupportedOpcode {
        context: &'static str,
        opcode: u8,
    },

    #[error("invalid value {value:#x} for {context}")]
    InvalidValue {
        context: &'static str,
        value: u32,
    },

    #[error("handshake failed: {0}")]
    HandshakeFailed(String),
}
