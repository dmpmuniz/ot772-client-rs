use rand::RngCore;
use std::net::Ipv4Addr;

use crate::codec::{PacketReader, PacketWriter};
use crate::crypto::{RSA_BLOCK_SIZE, RsaPrivateKey, RsaPublicKey, XteaKey};
use crate::error::ProtocolError;

pub const PROTOCOL_LOGIN: u8 = 0x01;
pub const OP_LOGIN_ERROR: u8 = 0x0A;
pub const OP_LOGIN_MOTD: u8 = 0x14;
pub const OP_LOGIN_UPDATE_PATCH: u8 = 0x1E;
pub const OP_LOGIN_UPDATE_FULL_FILE: u8 = 0x1F;
pub const OP_LOGIN_UPDATE_CHUNK: u8 = 0x20;
pub const OP_LOGIN_UPDATE_NEEDED: u8 = 0x28;
pub const OP_LOGIN_CHARACTERS: u8 = 0x64;

/// Login Server (`0x01`) request payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginRequest {
    pub os_type: u16,
    pub client_version: u16,
    pub dat_signature: u32,
    pub spr_signature: u32,
    pub pic_signature: u32,
    pub xtea_key: XteaKey,
    pub account_number: u32,
    pub password: String,
}

impl LoginRequest {
    /// Encodes the Login Server request matching `7.72/Tibia.exe` VA `0x004138d1..0x004139e0`.
    pub fn encode(&self, rsa: &RsaPublicKey) -> Result<Vec<u8>, ProtocolError> {
        let mut block = [0u8; RSA_BLOCK_SIZE];
        rand::thread_rng().fill_bytes(&mut block);

        let mut inner = PacketWriter::with_capacity(64);
        inner.write_u8(0x00);
        inner.write_bytes(&self.xtea_key.to_bytes());
        inner.write_u32(self.account_number);
        inner.write_string(&self.password);
        let inner_bytes = inner.into_bytes();
        if inner_bytes.len() > RSA_BLOCK_SIZE {
            return Err(ProtocolError::InvalidRsaBlock(
                "login credentials exceed 128-byte RSA block".to_owned(),
            ));
        }
        block[..inner_bytes.len()].copy_from_slice(&inner_bytes);

        let encrypted = rsa.encrypt_block_128(&block)?;

        let mut w = PacketWriter::with_capacity(17 + RSA_BLOCK_SIZE);
        w.write_u8(PROTOCOL_LOGIN);
        w.write_u16(self.os_type);
        w.write_u16(self.client_version);
        w.write_u32(self.dat_signature);
        w.write_u32(self.spr_signature);
        w.write_u32(self.pic_signature);
        w.write_bytes(&encrypted);
        Ok(w.into_bytes())
    }

    /// Encodes a plaintext Login Server request (Tibia <= 7.60, no RSA/XTEA).
    #[must_use]
    pub fn encode_plaintext(&self) -> Vec<u8> {
        let mut w = PacketWriter::with_capacity(64);
        w.write_u8(PROTOCOL_LOGIN);
        w.write_u16(self.os_type);
        w.write_u16(self.client_version);
        w.write_u32(self.dat_signature);
        w.write_u32(self.spr_signature);
        w.write_u32(self.pic_signature);
        w.write_u32(self.account_number);
        w.write_string(&self.password);
        w.into_bytes()
    }

    /// Server-side decoder for Login Server requests (used by tests and `DemoServer`).
    pub fn decode(packet: &[u8], rsa: &RsaPrivateKey) -> Result<Self, ProtocolError> {
        let mut r = PacketReader::new(packet);
        let opcode = r.read_u8()?;
        if opcode != PROTOCOL_LOGIN {
            return Err(ProtocolError::UnsupportedOpcode {
                context: "LoginRequest",
                opcode,
            });
        }
        let os_type = r.read_u16()?;
        let client_version = r.read_u16()?;
        let dat_signature = r.read_u32()?;
        let spr_signature = r.read_u32()?;
        let pic_signature = r.read_u32()?;
        let enc_slice = r.read_bytes(RSA_BLOCK_SIZE, "LoginRequest RSA block")?;
        let mut enc = [0u8; RSA_BLOCK_SIZE];
        enc.copy_from_slice(enc_slice);

        let dec = rsa.decrypt_block_128(&enc)?;
        let mut br = PacketReader::new(&dec);
        let lead = br.read_u8()?;
        if lead != 0 {
            return Err(ProtocolError::InvalidRsaBlock(format!(
                "expected leading 0x00 byte, got {lead:#04x}"
            )));
        }
        let key_slice = br.read_bytes(16, "LoginRequest XTEA key")?;
        let mut key_bytes = [0u8; 16];
        key_bytes.copy_from_slice(key_slice);
        let account_number = br.read_u32()?;
        let password = br.read_string()?;

        Ok(Self {
            os_type,
            client_version,
            dat_signature,
            spr_signature,
            pic_signature,
            xtea_key: XteaKey::from_bytes(key_bytes),
            account_number,
            password,
        })
    }
}

/// One entry in the Login Server character list (`0x64`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterEntry {
    pub name: String,
    pub world: String,
    pub ip: Ipv4Addr,
    pub port: u16,
}

/// Login Server response (decoded after XTEA decryption).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginResponse {
    Error(String),
    UpdatePatch {
        file_num: u8,
        patch_size: u32,
    },
    UpdateFullFile {
        file_num: u8,
        file_size: u32,
    },
    UpdateChunk {
        data: Vec<u8>,
    },
    UpdateNeeded,
    CharacterList {
        motd: Option<String>,
        characters: Vec<CharacterEntry>,
        premium_days: u16,
    },
}

impl LoginResponse {
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = PacketReader::new(payload);
        let mut motd = None;
        while r.remaining() > 0 {
            let op = r.read_u8()?;
            match op {
                OP_LOGIN_ERROR => return Ok(Self::Error(r.read_string()?)),
                OP_LOGIN_MOTD => motd = Some(r.read_string()?),
                OP_LOGIN_UPDATE_PATCH => {
                    return Ok(Self::UpdatePatch {
                        file_num: r.read_u8()?,
                        patch_size: r.read_u32()?,
                    });
                }
                OP_LOGIN_UPDATE_FULL_FILE => {
                    return Ok(Self::UpdateFullFile {
                        file_num: r.read_u8()?,
                        file_size: r.read_u32()?,
                    });
                }
                OP_LOGIN_UPDATE_CHUNK => {
                    let block_size = r.read_u16()? as usize;
                    let data = r.read_bytes(block_size, "UpdateChunk data")?.to_vec();
                    return Ok(Self::UpdateChunk { data });
                }
                OP_LOGIN_UPDATE_NEEDED => return Ok(Self::UpdateNeeded),
                OP_LOGIN_CHARACTERS => {
                    let count = r.read_u8()? as usize;
                    let mut characters = Vec::with_capacity(count);
                    for _ in 0..count {
                        let name = r.read_string()?;
                        let world = r.read_string()?;
                        let ip_b = r.read_bytes(4, "CharacterEntry IPv4")?;
                        let ip = Ipv4Addr::new(ip_b[0], ip_b[1], ip_b[2], ip_b[3]);
                        let port = r.read_u16()?;
                        characters.push(CharacterEntry {
                            name,
                            world,
                            ip,
                            port,
                        });
                    }
                    let premium_days = r.read_u16()?;
                    return Ok(Self::CharacterList {
                        motd,
                        characters,
                        premium_days,
                    });
                }
                _ => {
                    return Err(ProtocolError::UnsupportedOpcode {
                        context: "LoginResponse",
                        opcode: op,
                    });
                }
            }
        }
        Err(ProtocolError::HandshakeFailed(
            "empty login response".to_owned(),
        ))
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::with_capacity(128);
        match self {
            Self::Error(msg) => {
                w.write_u8(OP_LOGIN_ERROR);
                w.write_string(msg);
            }
            Self::UpdatePatch {
                file_num,
                patch_size,
            } => {
                w.write_u8(OP_LOGIN_UPDATE_PATCH);
                w.write_u8(*file_num);
                w.write_u32(*patch_size);
            }
            Self::UpdateFullFile {
                file_num,
                file_size,
            } => {
                w.write_u8(OP_LOGIN_UPDATE_FULL_FILE);
                w.write_u8(*file_num);
                w.write_u32(*file_size);
            }
            Self::UpdateChunk { data } => {
                w.write_u8(OP_LOGIN_UPDATE_CHUNK);
                w.write_u16(data.len() as u16);
                w.write_bytes(data);
            }
            Self::UpdateNeeded => {
                w.write_u8(OP_LOGIN_UPDATE_NEEDED);
            }
            Self::CharacterList {
                motd,
                characters,
                premium_days,
            } => {
                if let Some(m) = motd {
                    w.write_u8(OP_LOGIN_MOTD);
                    w.write_string(m);
                }
                w.write_u8(OP_LOGIN_CHARACTERS);
                w.write_u8(characters.len() as u8);
                for ch in characters {
                    w.write_string(&ch.name);
                    w.write_string(&ch.world);
                    w.write_bytes(&ch.ip.octets());
                    w.write_u16(ch.port);
                }
                w.write_u16(*premium_days);
            }
        }
        w.into_bytes()
    }
}
