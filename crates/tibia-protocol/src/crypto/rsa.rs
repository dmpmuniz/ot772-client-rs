use num_bigint::BigUint;
use std::str::FromStr;

use crate::error::ProtocolError;

/// RSA-1024 block size in bytes.
pub const RSA_BLOCK_SIZE: usize = 128;
/// Standard RSA public exponent used by OpenTibia servers.
pub const RSA_PUBLIC_EXPONENT: u32 = 65_537;

/// Standard OpenTibia (OTServ / OTHire / TFS-1.5-Downgrades) RSA-1024 public modulus.
pub const OTSERV_RSA_MODULUS: &str = "109120132967399429278860960508995541528237502902798129123468757937266291492576446330739696001110603907230888610072655818825358503429057592827629436413108566029093628212635953836686562675849720620786279431090218017681061521755056710823876476444260558147179707119674283982419152118103759076030616683978566631413";

/// Standard OpenTibia RSA prime `p`.
pub const OTSERV_RSA_P: &str = "14299623962416399520070177382898895550795403345466153217470516082934737582776038882967213386204600674145392845853859217990626450972452084065728686565928113";

/// Standard OpenTibia RSA prime `q`.
pub const OTSERV_RSA_Q: &str = "7630979195970404721891201847792002125535401292779123937207447574596692788513647179235335529307251350570728407373705564708871762033017096809910315212884101";

/// RSA-1024 public key used to encrypt the 128-byte login handshake block.
#[derive(Debug, Clone)]
pub struct RsaPublicKey {
    modulus: BigUint,
    exponent: BigUint,
}

impl RsaPublicKey {
    /// Parses a decimal modulus and exponent into an RSA public key.
    pub fn from_decimal(modulus: &str, exponent: u32) -> Result<Self, ProtocolError> {
        let modulus = BigUint::from_str(modulus.trim())
            .map_err(|e| ProtocolError::InvalidRsaBlock(format!("invalid modulus: {e}")))?;
        if modulus.bits() == 0 {
            return Err(ProtocolError::InvalidRsaBlock("zero modulus".to_owned()));
        }
        Ok(Self {
            modulus,
            exponent: BigUint::from(exponent),
        })
    }

    /// Standard OpenTibia public key (default for OTServ / OTHire / TFS-7.72 / DemoServer).
    #[must_use]
    pub fn otserv_default() -> Self {
        Self::from_decimal(OTSERV_RSA_MODULUS, RSA_PUBLIC_EXPONENT)
            .expect("OTSERV_RSA_MODULUS is valid")
    }

    /// Returns the modulus serialized as a fixed 128-byte big-endian buffer.
    pub fn modulus_bytes_be(&self) -> Result<[u8; RSA_BLOCK_SIZE], ProtocolError> {
        biguint_to_fixed_128(&self.modulus)
    }

    /// Raw big-endian modular exponentiation over a 128-byte block (`m^e mod n`).
    pub fn encrypt_block_128(
        &self,
        plain: &[u8; RSA_BLOCK_SIZE],
    ) -> Result<[u8; RSA_BLOCK_SIZE], ProtocolError> {
        let m = BigUint::from_bytes_be(plain);
        if m >= self.modulus {
            return Err(ProtocolError::InvalidRsaBlock(
                "plaintext >= modulus".to_owned(),
            ));
        }
        let c = m.modpow(&self.exponent, &self.modulus);
        biguint_to_fixed_128(&c)
    }
}

/// RSA-1024 private key (used by tests and the built-in localhost demo server).
#[derive(Debug, Clone)]
pub struct RsaPrivateKey {
    modulus: BigUint,
    private_exponent: BigUint,
}

impl RsaPrivateKey {
    /// Constructs a private key from decimal primes `p`, `q`, and public exponent `e`.
    pub fn from_primes_decimal(p: &str, q: &str, e: u32) -> Result<Self, ProtocolError> {
        let p = BigUint::from_str(p.trim())
            .map_err(|err| ProtocolError::InvalidRsaBlock(format!("invalid prime p: {err}")))?;
        let q = BigUint::from_str(q.trim())
            .map_err(|err| ProtocolError::InvalidRsaBlock(format!("invalid prime q: {err}")))?;
        let one = BigUint::from(1u8);
        let modulus = &p * &q;
        let phi = (&p - &one) * (&q - &one);
        let e_big = BigUint::from(e);
        let private_exponent = e_big
            .modinv(&phi)
            .ok_or_else(|| ProtocolError::InvalidRsaBlock("e is not invertible mod phi".to_owned()))?;
        Ok(Self {
            modulus,
            private_exponent,
        })
    }

    /// Standard OpenTibia private key (for local testing / DemoServer).
    #[must_use]
    pub fn otserv_default() -> Self {
        Self::from_primes_decimal(OTSERV_RSA_P, OTSERV_RSA_Q, RSA_PUBLIC_EXPONENT)
            .expect("OTServ RSA primes are valid")
    }

    /// Returns the matching public key.
    #[must_use]
    pub fn public_key(&self) -> RsaPublicKey {
        RsaPublicKey {
            modulus: self.modulus.clone(),
            exponent: BigUint::from(RSA_PUBLIC_EXPONENT),
        }
    }

    /// Raw big-endian decryption of a 128-byte RSA block (`c^d mod n`).
    pub fn decrypt_block_128(
        &self,
        cipher: &[u8; RSA_BLOCK_SIZE],
    ) -> Result<[u8; RSA_BLOCK_SIZE], ProtocolError> {
        let c = BigUint::from_bytes_be(cipher);
        let m = c.modpow(&self.private_exponent, &self.modulus);
        biguint_to_fixed_128(&m)
    }
}

fn biguint_to_fixed_128(v: &BigUint) -> Result<[u8; RSA_BLOCK_SIZE], ProtocolError> {
    let bytes = v.to_bytes_be();
    if bytes.len() > RSA_BLOCK_SIZE {
        return Err(ProtocolError::InvalidRsaBlock(format!(
            "result length {} exceeds {RSA_BLOCK_SIZE} bytes",
            bytes.len()
        )));
    }
    let mut out = [0u8; RSA_BLOCK_SIZE];
    let offset = RSA_BLOCK_SIZE - bytes.len();
    out[offset..].copy_from_slice(&bytes);
    Ok(out)
}
