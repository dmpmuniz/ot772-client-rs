#![forbid(unsafe_code)]

//! OpenTibia 7.72 protocol crate (primary target: 7.72, decoupled
//! via [`ProtocolProfile`] for 7.60 plaintext and 7.80/7.92 extensions).

pub mod codec;
pub mod crypto;
pub mod demo_server;
pub mod error;
pub mod framing;
pub mod game;
pub mod login;
pub mod profile;
pub mod session;

pub use codec::{
    Direction, ItemMetaLookup, ItemStack, NoExtraByteLookup, Outfit, PacketReader, PacketWriter,
    Position,
};
pub use crypto::{
    OTSERV_RSA_MODULUS, OTSERV_RSA_P, OTSERV_RSA_Q, RSA_BLOCK_SIZE, RSA_PUBLIC_EXPONENT,
    RsaPrivateKey, RsaPublicKey, XteaKey,
};
pub use demo_server::DemoServer772;
pub use error::ProtocolError;
pub use framing::{read_frame, write_frame};
pub use game::{
    ClientMessage, CreatureData, GameLoginRequest, MapThingData, MapTileData, PlayerStatsData,
    ServerMessage, SkillData, decode_server_packet, visible_floors,
};
pub use login::{CharacterEntry, LoginRequest, LoginResponse};
pub use profile::{
    AwareRange, CryptoMode, GameLoginMode, Profile760, Profile772, Profile792, ProtocolFeatures,
    ProtocolProfile,
};
pub use session::{
    GameClient, LoginClient, PACKET_TRACE_CAPACITY, PacketDirection, PacketTraceEntry,
};
