use rand::RngCore;

use crate::error::ProtocolError;

/// XTEA delta constant verified in `7.72/Tibia.exe` (VA `0x00508d04`: `sub eax, 0x61c88647`).
pub const XTEA_DELTA: u32 = 0x9E37_79B9;
/// Initial decryption sum (`32 * XTEA_DELTA mod 2^32`), verified at VA `0x00508e12`.
pub const XTEA_INIT_DEC_SUM: u32 = 0xC6EF_3720;
/// Number of XTEA Feistel cycles (64 rounds total).
pub const XTEA_ROUNDS: usize = 32;

/// 128-bit XTEA key stored as four little-endian `u32` words (matches i386 client).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XteaKey {
    words: [u32; 4],
}

impl XteaKey {
    /// Creates an XTEA key from 16 raw bytes interpreted as 4 little-endian `u32` words.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self {
            words: [
                u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
                u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
                u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
            ],
        }
    }

    /// Generates a random 128-bit XTEA key.
    #[must_use]
    pub fn random() -> Self {
        let mut bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut bytes);
        Self::from_bytes(bytes)
    }

    /// Serializes the key back to 16 little-endian bytes.
    #[must_use]
    pub fn to_bytes(self) -> [u8; 16] {
        let mut out = [0u8; 16];
        for (i, w) in self.words.into_iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    /// Encrypts one 8-byte block in place using 32-cycle little-endian XTEA.
    pub fn encrypt_block(&self, block: &mut [u8; 8]) {
        let mut v0 = u32::from_le_bytes([block[0], block[1], block[2], block[3]]);
        let mut v1 = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
        let mut sum: u32 = 0;

        for _ in 0..XTEA_ROUNDS {
            let k0 = self.words[(sum & 3) as usize];
            v0 = v0.wrapping_add((((v1 << 4) ^ (v1 >> 5)).wrapping_add(v1)) ^ sum.wrapping_add(k0));
            sum = sum.wrapping_add(XTEA_DELTA);
            let k1 = self.words[((sum >> 11) & 3) as usize];
            v1 = v1.wrapping_add((((v0 << 4) ^ (v0 >> 5)).wrapping_add(v0)) ^ sum.wrapping_add(k1));
        }

        block[0..4].copy_from_slice(&v0.to_le_bytes());
        block[4..8].copy_from_slice(&v1.to_le_bytes());
    }

    /// Decrypts one 8-byte block in place using 32-cycle little-endian XTEA.
    pub fn decrypt_block(&self, block: &mut [u8; 8]) {
        let mut v0 = u32::from_le_bytes([block[0], block[1], block[2], block[3]]);
        let mut v1 = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
        let mut sum: u32 = XTEA_INIT_DEC_SUM;

        for _ in 0..XTEA_ROUNDS {
            let k1 = self.words[((sum >> 11) & 3) as usize];
            v1 = v1.wrapping_sub((((v0 << 4) ^ (v0 >> 5)).wrapping_add(v0)) ^ sum.wrapping_add(k1));
            sum = sum.wrapping_sub(XTEA_DELTA);
            let k0 = self.words[(sum & 3) as usize];
            v0 = v0.wrapping_sub((((v1 << 4) ^ (v1 >> 5)).wrapping_add(v1)) ^ sum.wrapping_add(k0));
        }

        block[0..4].copy_from_slice(&v0.to_le_bytes());
        block[4..8].copy_from_slice(&v1.to_le_bytes());
    }

    /// Wraps a payload with its inner `u16 LE` length and random padding to a
    /// multiple of 8 bytes, then encrypts all 8-byte blocks (no Adler-32 in 7.72).
    ///
    /// The caller sends the returned slice framed with an outer `u16 LE` length.
    #[must_use]
    pub fn wrap_packet(&self, payload: &[u8]) -> Vec<u8> {
        let inner_len = payload.len();
        let unpadded = 2 + inner_len;
        let pad = (8 - (unpadded % 8)) % 8;
        let mut buf = Vec::with_capacity(unpadded + pad);
        buf.extend_from_slice(&(inner_len as u16).to_le_bytes());
        buf.extend_from_slice(payload);
        if pad > 0 {
            let mut rng = rand::thread_rng();
            let start = buf.len();
            buf.resize(start + pad, 0);
            rng.fill_bytes(&mut buf[start..]);
        }

        for chunk in buf.as_chunks_mut::<8>().0 {
            self.encrypt_block(chunk);
        }
        buf
    }

    /// Decrypts an XTEA-framed payload and returns the exact inner payload bytes.
    pub fn unwrap_packet(&self, encrypted: &[u8]) -> Result<Vec<u8>, ProtocolError> {
        if encrypted.is_empty() || !encrypted.len().is_multiple_of(8) {
            return Err(ProtocolError::UnalignedXteaPayload(encrypted.len()));
        }
        let mut buf = encrypted.to_vec();
        for chunk in buf.as_chunks_mut::<8>().0 {
            self.decrypt_block(chunk);
        }

        let inner_len = u16::from_le_bytes([buf[0], buf[1]]) as usize;
        if 2 + inner_len > buf.len() {
            return Err(ProtocolError::InvalidPacketLength(inner_len));
        }
        buf.truncate(2 + inner_len);
        Ok(buf.split_off(2))
    }
}
