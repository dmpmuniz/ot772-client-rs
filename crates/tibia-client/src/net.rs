use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tibia_assets::ClassicAssetPack;
use tibia_protocol::{
    CharacterEntry, ClientMessage, GameClient, GameLoginMode, LoginClient, LoginResponse,
    Profile760, Profile772, Profile792, ProtocolProfile, RsaPublicKey, ServerMessage,
};
use tibia_world::DatItemMetaLookup;

/// Connection parameters for launching a live game session.
#[derive(Debug, Clone)]
pub struct ConnectConfig {
    pub host: String,
    pub login_port: u16,
    pub client_version: u16,
    pub account_number: u32,
    pub password: String,
    pub character_name: Option<String>,
    pub rsa_public_key: RsaPublicKey,
    pub login_mode: GameLoginMode,
}

/// Result of a successful Login Server (`0x01`) handshake.
#[derive(Debug, Clone)]
pub struct LoginResult {
    pub motd: Option<String>,
    pub characters: Vec<CharacterEntry>,
    pub premium_days: u16,
}

fn select_profile(version: u16, login_mode: GameLoginMode) -> Box<dyn ProtocolProfile> {
    match version {
        760 => Box::new(Profile760),
        780 | 781 | 792 => Box::new(Profile792),
        _ => Box::new(Profile772 { login_mode }),
    }
}

/// Handle to the background TCP network thread.
pub struct NetSession {
    pub tx: Sender<ClientMessage>,
    pub rx: Receiver<Vec<ServerMessage>>,
    handle: Option<JoinHandle<()>>,
}

impl NetSession {
    /// Executes only the Login Server (`0x01`) handshake and returns the account's character list.
    pub fn authenticate_login(cfg: &ConnectConfig, pack: &ClassicAssetPack) -> Result<LoginResult> {
        let profile = select_profile(cfg.client_version, cfg.login_mode);
        let login_addr = format!("{}:{}", cfg.host, cfg.login_port);
        let resp = LoginClient::authenticate(
            &login_addr,
            profile.as_ref(),
            &cfg.rsa_public_key,
            pack.dat.signature,
            pack.spr.signature,
            pack.pic.signature,
            cfg.account_number,
            &cfg.password,
        )
        .with_context(|| format!("login server handshake failed ({login_addr})"))?;

        match resp {
            LoginResponse::Error(msg) => bail!("login rejected: {msg}"),
            LoginResponse::UpdatePatch {
                file_num,
                patch_size,
            } => bail!("client patch required (file #{file_num}, {patch_size} bytes)"),
            LoginResponse::UpdateFullFile {
                file_num,
                file_size,
            } => bail!("full file update required (file #{file_num}, {file_size} bytes)"),
            LoginResponse::UpdateChunk { data } => {
                bail!("unexpected update chunk ({} bytes) during login", data.len())
            }
            LoginResponse::UpdateNeeded => bail!("client update needed"),
            LoginResponse::CharacterList {
                motd,
                characters,
                premium_days,
            } => Ok(LoginResult {
                motd,
                characters,
                premium_days,
            }),
        }
    }

    /// Connects to the selected character's Game Server (`0x0A`) and spawns the TCP loop.
    pub fn enter_character(
        cfg: &ConnectConfig,
        pack: &ClassicAssetPack,
        entry: &CharacterEntry,
    ) -> Result<Self> {
        let profile = select_profile(cfg.client_version, cfg.login_mode);
        let game_addr = format!("{}:{}", entry.ip, entry.port);
        let mut game = GameClient::connect(
            &game_addr,
            profile.as_ref(),
            &cfg.rsa_public_key,
            cfg.account_number,
            &entry.name,
            &cfg.password,
            false,
        )
        .with_context(|| format!("game server connect failed ({game_addr})"))?;

        // Wait for initial packet batch using the full 10-second handshake timeout.
        let meta = DatItemMetaLookup::new(&pack.dat);
        let (out_tx, out_rx) = mpsc::channel::<Vec<ServerMessage>>();
        let (in_tx, in_rx) = mpsc::channel::<ClientMessage>();

        let initial = game
            .recv_messages(&meta)
            .context("failed to read initial world snapshot")?;
        let _ = out_tx.send(initial);

        // Switch to non-blocking mode with partial-frame buffering in `GameClient`.
        game.set_nonblocking(true)?;

        let dat_clone = pack.dat.clone();
        let handle = thread::spawn(move || {
            let meta = DatItemMetaLookup::new(&dat_clone);
            loop {
                let mut did_work = false;
                while let Ok(cmd) = in_rx.try_recv() {
                    did_work = true;
                    let is_logout = matches!(cmd, ClientMessage::Logout);
                    if game.send(&cmd).is_err() || is_logout {
                        return;
                    }
                }
                match game.try_recv_messages(&meta) {
                    Ok(Some(msgs)) => {
                        did_work = true;
                        if msgs.iter().any(|m| matches!(m, ServerMessage::Ping))
                            && game.send(&ClientMessage::Ping).is_err()
                        {
                            let _ = out_tx.send(vec![ServerMessage::LoginError(
                                "Disconnected from server.".to_owned(),
                            )]);
                            return;
                        }
                        if out_tx.send(msgs).is_err() {
                            return;
                        }
                    }
                    Ok(None) => {}
                    Err(_) => {
                        let _ = out_tx.send(vec![ServerMessage::LoginError(
                            "Disconnected from server.".to_owned(),
                        )]);
                        return;
                    }
                }
                if !did_work {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        });

        Ok(Self {
            tx: in_tx,
            rx: out_rx,
            handle: Some(handle),
        })
    }

    /// Performs both Login (`0x01`) and Game (`0x0A`) handshakes sequentially.
    pub fn connect(cfg: &ConnectConfig, pack: &ClassicAssetPack) -> Result<Self> {
        let login = Self::authenticate_login(cfg, pack)?;
        let selected = if let Some(wanted) = &cfg.character_name {
            login
                .characters
                .into_iter()
                .find(|c| c.name.eq_ignore_ascii_case(wanted))
                .with_context(|| format!("character '{wanted}' not found in account"))?
        } else {
            login
                .characters
                .into_iter()
                .next()
                .context("account returned empty character list")?
        };
        Self::enter_character(cfg, pack, &selected)
    }

    pub fn shutdown(mut self) {
        let _ = self.tx.send(ClientMessage::Logout);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
