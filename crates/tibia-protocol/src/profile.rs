/// Defines how many tiles around the player the server keeps live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AwareRange {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}

impl AwareRange {
    /// Classic Tibia server aware range: 18 columns x 14 rows (`dx=8, dy=6`).
    #[must_use]
    pub const fn classic_772() -> Self {
        Self {
            left: 8,
            right: 9,
            top: 6,
            bottom: 7,
        }
    }

    #[must_use]
    pub const fn width(self) -> usize {
        (self.left + self.right + 1) as usize
    }

    #[must_use]
    pub const fn height(self) -> usize {
        (self.top + self.bottom + 1) as usize
    }
}

/// Transport encryption strategy for a protocol profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoMode {
    /// Tibia <= 7.60 (unencrypted TCP frames).
    Plaintext,
    /// Tibia >= 7.70 (RSA-1024 login block + XTEA 32-cycle frames).
    RsaXtea,
}

/// Placement of `os` (`u16`) and `client_version` (`u16`) in the Game Server `0x0A` packet.
///
/// Discovered during RE of `7.72/Tibia.exe` vs `go-tibia772`:
/// - `OuterVersion`: verified in `7.72/Tibia.exe` VA `0x004140df..0x0041411c`, OTHire, TFS-7.72.
/// - `InnerRsaVersion`: used by `go-tibia772/internal/network/domain/communication/login.go`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameLoginMode {
    OuterVersion,
    InnerRsaVersion,
}

/// Feature flags differentiating classic protocol revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtocolFeatures {
    pub has_outfit_addons: bool,
    pub has_stamina: bool,
    pub has_charges_flag: bool,
    pub has_adler32: bool,
    pub aware_range: AwareRange,
}

/// Decouples protocol version specifics from the world state and renderer.
pub trait ProtocolProfile: Send + Sync + 'static {
    fn client_version(&self) -> u16;
    fn crypto_mode(&self) -> CryptoMode;
    fn game_login_mode(&self) -> GameLoginMode;
    fn features(&self) -> ProtocolFeatures;
    fn os_type(&self) -> u16 {
        2 // Windows client convention expected by classic OTServs
    }
}

/// Primary base profile: Tibia 7.72 (last pure pre-hotkey/stamina/addon release).
#[derive(Debug, Clone, Copy)]
pub struct Profile772 {
    pub login_mode: GameLoginMode,
}

impl Default for Profile772 {
    fn default() -> Self {
        Self {
            login_mode: GameLoginMode::OuterVersion,
        }
    }
}

impl ProtocolProfile for Profile772 {
    fn client_version(&self) -> u16 {
        772
    }

    fn crypto_mode(&self) -> CryptoMode {
        CryptoMode::RsaXtea
    }

    fn game_login_mode(&self) -> GameLoginMode {
        self.login_mode
    }

    fn features(&self) -> ProtocolFeatures {
        ProtocolFeatures {
            has_outfit_addons: false,
            has_stamina: false,
            has_charges_flag: false,
            has_adler32: false,
            aware_range: AwareRange::classic_772(),
        }
    }
}

/// Future/compatibility profile: Tibia 7.60 (plaintext TCP).
#[derive(Debug, Clone, Copy, Default)]
pub struct Profile760;

impl ProtocolProfile for Profile760 {
    fn client_version(&self) -> u16 {
        760
    }

    fn crypto_mode(&self) -> CryptoMode {
        CryptoMode::Plaintext
    }

    fn game_login_mode(&self) -> GameLoginMode {
        GameLoginMode::OuterVersion
    }

    fn features(&self) -> ProtocolFeatures {
        ProtocolFeatures {
            has_outfit_addons: false,
            has_stamina: false,
            has_charges_flag: false,
            has_adler32: false,
            aware_range: AwareRange::classic_772(),
        }
    }
}

/// Future/compatibility profile: Tibia 7.92 (addons + stamina + charges flag).
#[derive(Debug, Clone, Copy, Default)]
pub struct Profile792;

impl ProtocolProfile for Profile792 {
    fn client_version(&self) -> u16 {
        792
    }

    fn crypto_mode(&self) -> CryptoMode {
        CryptoMode::RsaXtea
    }

    fn game_login_mode(&self) -> GameLoginMode {
        GameLoginMode::OuterVersion
    }

    fn features(&self) -> ProtocolFeatures {
        ProtocolFeatures {
            has_outfit_addons: true,
            has_stamina: true,
            has_charges_flag: true,
            has_adler32: false,
            aware_range: AwareRange::classic_772(),
        }
    }
}
