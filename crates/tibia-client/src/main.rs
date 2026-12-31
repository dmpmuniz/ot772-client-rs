#![forbid(unsafe_code)]

mod config;
mod net;
mod overlays;
mod palette;
mod projection;
mod renderer;
mod skin;
mod surface;
mod vulkan;
mod web;
mod window;

use std::env;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tibia_assets::{AssetProvider, ClassicAssetPack, DatSchema, SprFormat, load_hd_overlay};
use tibia_protocol::{
    AwareRange, ClientMessage, DemoServer772, Direction, GameLoginMode, Position, RsaPublicKey,
};
use tibia_world::WorldState;

use crate::config::ClientConfig;
use crate::net::{ConnectConfig, NetSession};
use crate::overlays::{ActiveOverlay, ConsoleTab, PopupAction, PopupMenuState};
use crate::projection::ObliqueClassicProjection;
use crate::renderer::{
    ConsoleUiState, LoginModal, LoginScreenState, SoftwareRenderer, ViewportMode, VisualStyle,
};
use crate::vulkan::{RenderBackend, VulkanHeadlessPipeline};
use crate::window::{AppScreen, ClientApp};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum RsaProfile {
    #[default]
    OtServ,
}

struct Args {
    demo: bool,
    login_ui: bool,
    host: String,
    login_port: u16,
    account: u32,
    password: String,
    character: Option<String>,
    assets_dir: PathBuf,
    hd_pack: Option<PathBuf>,
    config_path: Option<PathBuf>,
    version: u16,
    rsa_profile: RsaProfile,
    rsa_modulus: Option<String>,
    login_mode: GameLoginMode,
    viewport: ViewportMode,
    visual_style: VisualStyle,
    backend: RenderBackend,
    web_port: Option<u16>,
    headless_render: Option<PathBuf>,
    headless_scene: String,
    headless_login_render: Option<PathBuf>,
}

fn parse_args() -> Result<Args> {
    let mut demo = false;
    let mut login_ui = false;
    let mut host = "127.0.0.1".to_owned();
    let mut login_port = 7171u16;
    let mut account = 123456u32;
    let mut password = "demo".to_owned();
    let mut character = None;
    let mut assets_dir = env::var_os("OT772_ASSETS_DIR")
        .or_else(|| env::var_os("TIBIA_ASSETS_DIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("assets"));
    let mut hd_pack = None;
    let mut config_path = None;
    let mut version = 772u16;
    let mut rsa_profile = RsaProfile::OtServ;
    let mut rsa_modulus = None;
    let mut login_mode = GameLoginMode::OuterVersion;
    let mut viewport = ViewportMode::ExtendedFogOfWar {
        cols: 17,
        rows: 13,
    };
    let mut visual_style = VisualStyle::HdEnhanced;
    let mut backend = RenderBackend::Vulkan;
    let mut web_port = None;
    let mut headless_render = None;
    let mut headless_scene = "classic".to_owned();
    let mut headless_login_render = None;

    let mut it = env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--demo" => demo = true,
            "--login-ui" => login_ui = true,
            "--host" => host = it.next().context("missing value for --host")?,
            "--login-port" => {
                login_port = it
                    .next()
                    .context("missing value for --login-port")?
                    .parse()
                    .context("invalid --login-port")?;
            }
            "--account" => {
                account = it
                    .next()
                    .context("missing value for --account")?
                    .parse()
                    .context("invalid --account")?;
            }
            "--password" => password = it.next().context("missing value for --password")?,
            "--character" => character = Some(it.next().context("missing value for --character")?),
            "--assets" => assets_dir = PathBuf::from(it.next().context("missing value for --assets")?),
            "--hd-pack" => hd_pack = Some(PathBuf::from(it.next().context("missing value for --hd-pack")?)),
            "--config" => config_path = Some(PathBuf::from(it.next().context("missing value for --config")?)),
            "--version" => {
                version = it
                    .next()
                    .context("missing value for --version")?
                    .parse()
                    .context("invalid --version")?;
            }
            "--rsa-profile" => {
                let p = it.next().context("missing value for --rsa-profile")?;
                rsa_profile = match p.to_ascii_lowercase().as_str() {
                    "otserv" => RsaProfile::OtServ,
                    other => {
                        bail!("invalid --rsa-profile '{other}' (expected 'otserv'; use --rsa-key for custom modulus)")
                    }
                };
            }
            "--rsa-key" => rsa_modulus = Some(it.next().context("missing value for --rsa-key")?),
            "--login-mode" => {
                let m = it.next().context("missing value for --login-mode")?;
                login_mode = match m.as_str() {
                    "outer" => GameLoginMode::OuterVersion,
                    "inner" => GameLoginMode::InnerRsaVersion,
                    other => bail!("invalid --login-mode '{other}' (expected 'outer' or 'inner')"),
                };
            }
            "--mode" => {
                let m = it.next().context("missing value for --mode")?;
                match m.as_str() {
                    "classic" | "enhanced" | "hd" | "hd-enhanced" => {
                        viewport = ViewportMode::ExtendedFogOfWar {
                            cols: 17,
                            rows: 13,
                        };
                        visual_style = VisualStyle::HdEnhanced;
                    }
                    other => bail!("invalid --mode '{other}' (expected 'enhanced')"),
                }
            }
            "--viewport" => {
                let v = it.next().context("missing value for --viewport")?;
                match v.as_str() {
                    "classic" | "extended" => {
                        viewport = ViewportMode::ExtendedFogOfWar {
                            cols: 17,
                            rows: 13,
                        };
                        visual_style = VisualStyle::HdEnhanced;
                    }
                    other => bail!("invalid --viewport '{other}' (expected 'extended')"),
                }
            }
            "--visual-style" => {
                let s = it.next().context("missing value for --visual-style")?;
                match s.as_str() {
                    "classic" | "hd-enhanced" | "enhanced" | "aoe2" => {
                        viewport = ViewportMode::ExtendedFogOfWar {
                            cols: 17,
                            rows: 13,
                        };
                        visual_style = VisualStyle::HdEnhanced;
                    }
                    other => bail!(
                        "invalid --visual-style '{other}' (expected 'enhanced')"
                    ),
                }
            }
            "--renderer" => {
                let r = it.next().context("missing value for --renderer")?;
                backend = match r.as_str() {
                    "vulkan" | "vk" => RenderBackend::Vulkan,
                    "cpu" => RenderBackend::Cpu,
                    other => bail!("invalid --renderer '{other}' (expected 'vulkan' or 'cpu')"),
                };
            }
            "--web-port" => {
                web_port = Some(
                    it.next()
                        .context("missing value for --web-port")?
                        .parse()
                        .context("invalid --web-port")?,
                );
            }
            "--headless-render" => {
                headless_render = Some(PathBuf::from(
                    it.next().context("missing value for --headless-render")?,
                ));
            }
            "--headless-scene" => {
                headless_scene = it.next().context("missing value for --headless-scene")?;
            }
            "--headless-login-render" => {
                headless_login_render = Some(PathBuf::from(
                    it.next().context("missing value for --headless-login-render")?,
                ));
            }
            "--help" | "-h" => {
                println!(
                    "tibia-client — OpenTibia 7.72 Rust Client\n\
                     Options:\n\
                       --demo                          Start built-in localhost 7.72 RSA+XTEA demo server\n\
                       --login-ui                      Open classic Tibia.pic login screen before entering world\n\
                       --host <ip>                     Login server host (default: 127.0.0.1)\n\
                       --login-port <port>             Login server port (default: 7171)\n\
                       --account <num>                 Account number\n\
                       --password <pw>                 Account password\n\
                       --character <name>              Character name (defaults to first)\n\
                       --assets <dir>                  User-supplied asset dir (env: OT772_ASSETS_DIR, default: assets)\n\
                       --hd-pack <dir>                 Custom HD PNG override pack dir (pack.toml + sprites/*.png)\n\
                       --version <760|772|780|792>     Asset/protocol version (default: 772)\n\
                       --rsa-profile <otserv>          RSA-1024 key profile (default: otserv)\n\
                       --rsa-key <decimal>             Custom RSA-1024 modulus (overrides --rsa-profile)\n\
                       --login-mode <outer|inner>      Game 0x0A header placement (outer=7.72/OTHire, inner=go-tibia772)\n\
                       --mode <classic|enhanced>       Client mode: classic (1:1 800x600 15x11) or enhanced (upscaled 1280x720 21x13)\n\
                       --viewport <classic|extended>   Alias for --mode\n\
                       --visual-style <classic|hd-enhanced> Alias for --mode\n\
                       --headless-render <out.png>     Connect, exercise gameplay, render PNG and exit\n\
                       --headless-login-render <out.png> Render classic Tibia.pic login screen PNG and exit"
                );
                std::process::exit(0);
            }
            other => bail!("unknown argument '{other}' (use --help)"),
        }
    }

    Ok(Args {
        demo,
        login_ui,
        host,
        login_port,
        account,
        password,
        character,
        assets_dir,
        hd_pack,
        config_path,
        version,
        rsa_profile,
        rsa_modulus,
        login_mode,
        viewport,
        visual_style,
        backend,
        web_port,
        headless_render,
        headless_scene,
        headless_login_render,
    })
}

fn recv_and_apply(
    net: &NetSession,
    world: &mut WorldState,
    pack: &ClassicAssetPack,
) -> Result<()> {
    let batch = net
        .rx
        .recv_timeout(Duration::from_secs(2))
        .context("timed out waiting for server packet")?;
    for msg in batch {
        world.apply_message_with_dat(msg, Some(&pack.dat));
    }
    Ok(())
}

fn main() -> Result<()> {
    let args = parse_args()?;
    let schema = DatSchema::from_client_version(args.version)
        .with_context(|| format!("unsupported asset schema version {}", args.version))?;
    let pack = ClassicAssetPack::from_dir(&args.assets_dir, schema, SprFormat::ClassicU16)
        .with_context(|| {
            format!(
                "failed to load assets from '{}'. Provide --assets <dir> or set OT772_ASSETS_DIR pointing to a directory containing Tibia.dat, Tibia.spr, and Tibia.pic.",
                args.assets_dir.display()
            )
        })?;

    let hd_overlay = if let Some(hd_dir) = &args.hd_pack {
        let (ov, manifest) = load_hd_overlay(pack.clone(), hd_dir)
            .with_context(|| format!("failed to load HD pack from {}", hd_dir.display()))?;
        println!(
            "loaded HD pack '{}' (tile_size={}px)",
            manifest.name, manifest.tile_size_px
        );
        Some(ov)
    } else {
        None
    };

    let assets: &dyn AssetProvider = match &hd_overlay {
        Some(ov) => ov,
        None => &pack,
    };

    if let Some(out_path) = args.headless_login_render {
        let mut renderer = SoftwareRenderer::new();
        let state = LoginScreenState {
            account: args.account.to_string(),
            password: args.password.clone(),
            host: args.host.clone(),
            port: args.login_port.to_string(),
            focused_field: 0,
            status: "Ready to connect.".to_owned(),
            modal: LoginModal::EnterGame,
        };
        let fb = renderer.render_login_screen(assets, &state);
        fb.save_png(&out_path)?;
        println!(
            "rendered {}x{} login screen to {}",
            fb.width,
            fb.height,
            out_path.display()
        );
        return Ok(());
    }

    let demo_server = if args.demo {
        Some(DemoServer772::start(args.login_mode).context("failed to start built-in demo server")?)
    } else {
        None
    };

    let (host, login_port) = if let Some(srv) = &demo_server {
        ("127.0.0.1".to_owned(), srv.login_addr.port())
    } else {
        (args.host.clone(), args.login_port)
    };

    let rsa = match &args.rsa_modulus {
        Some(m) => RsaPublicKey::from_decimal(m, 65_537)?,
        None => match args.rsa_profile {
            RsaProfile::OtServ => RsaPublicKey::otserv_default(),
        },
    };

    let cfg = ConnectConfig {
        host: host.clone(),
        login_port,
        client_version: args.version,
        account_number: args.account,
        password: args.password.clone(),
        character_name: args.character.clone(),
        rsa_public_key: rsa,
        login_mode: args.login_mode,
    };

    let cfg_path = args.config_path.unwrap_or_else(ClientConfig::default_path);
    let client_cfg = ClientConfig::load_from(&cfg_path);

    if let Some(wp) = args.web_port {
        let (world, screen) = if args.login_ui {
            (
                WorldState::new(AwareRange::classic_772()),
                AppScreen::Login(LoginScreenState {
                    account: args.account.to_string(),
                    password: args.password,
                    host,
                    port: login_port.to_string(),
                    focused_field: 0,
                    status: "Press Enter to connect.".to_owned(),
                    modal: LoginModal::None,
                }),
            )
        } else {
            let net = NetSession::connect(&cfg, &pack)?;
            let mut w = WorldState::new(AwareRange::classic_772());
            while let Ok(batch) = net.rx.try_recv() {
                for msg in batch {
                    w.apply_message_with_dat(msg, Some(&pack.dat));
                }
            }
            (w, AppScreen::InGame(net))
        };
        let res = web::run_web_server(
            wp,
            world,
            &pack,
            assets,
            screen,
            cfg,
            client_cfg,
            cfg_path,
            args.viewport,
            args.visual_style,
            args.backend,
        );
        if let Some(srv) = demo_server {
            srv.stop();
        }
        return res;
    }

    if args.login_ui && args.headless_render.is_none() {
        let world = WorldState::new(AwareRange::classic_772());
        let login_state = LoginScreenState {
            account: args.account.to_string(),
            password: args.password,
            host,
            port: login_port.to_string(),
            focused_field: 0,
            status: "Press Enter to connect.".to_owned(),
            modal: LoginModal::None,
        };
        let res = ClientApp::run_with_login(
            world,
            &pack,
            assets,
            login_state,
            cfg,
            client_cfg,
            cfg_path,
            args.viewport,
            args.visual_style,
            args.backend,
        );
        if let Some(srv) = demo_server {
            srv.stop();
        }
        return res;
    }

    let net = NetSession::connect(&cfg, &pack)?;
    let mut world = WorldState::new(AwareRange::classic_772());

    while let Ok(batch) = net.rx.try_recv() {
        for msg in batch {
            world.apply_message_with_dat(msg, Some(&pack.dat));
        }
    }

    if let Some(out_path) = args.headless_render {
        // Always open Backpack so slots & stackable counts are exercised.
        let _ = net.tx.send(ClientMessage::UseItem {
            pos: Position::new(0xFFFF, 3, 0),
            item_id: 2854,
            stack_pos: 0,
            index: 0,
        });
        let _ = recv_and_apply(&net, &mut world, &pack);

        let mut console = ConsoleUiState {
            anim_tick: 1,
            show_skills: false,
            show_battle: true,
            minimap_zoom: 2,
            speech_mode: 1,
            config_snapshot: client_cfg.clone(),
            ..ConsoleUiState::default()
        };

        match args.headless_scene.as_str() {
            "floor6" => {
                // Walk East 3, North 2 onto the stairs (32003, 31998, 7) -> floor z=6 balcony!
                for dir in [
                    Direction::East,
                    Direction::East,
                    Direction::East,
                    Direction::North,
                    Direction::North,
                ] {
                    let _ = net.tx.send(ClientMessage::Walk(dir));
                    let _ = recv_and_apply(&net, &mut world, &pack);
                }
                world.automap.add_mark(tibia_world::AutomapMark {
                    pos: Position::new(32003, 31997, 6),
                    icon: 1,
                    description: "Watchtower".to_owned(),
                });
            }
            "floor8" => {
                // Walk South 2, West 3 onto the sewer grate (31997, 32002, 7) -> floor z=8 cellar!
                for dir in [
                    Direction::South,
                    Direction::South,
                    Direction::West,
                    Direction::West,
                    Direction::West,
                ] {
                    let _ = net.tx.send(ClientMessage::Walk(dir));
                    let _ = recv_and_apply(&net, &mut world, &pack);
                }
            }
            "outfit" => {
                let _ = net.tx.send(ClientMessage::RequestOutfit);
                let _ = recv_and_apply(&net, &mut world, &pack);
            }
            "trade" => {
                let _ = net.tx.send(ClientMessage::RequestTrade {
                    pos: Position::new(0xFFFF, 0x40, 0),
                    item_id: 3264,
                    stack_pos: 0,
                    player_id: 0x1000_0002,
                });
                let _ = recv_and_apply(&net, &mut world, &pack);
                console.popup = Some(PopupMenuState {
                    x: 240,
                    y: 220,
                    target_pos: Some(Position::new(32002, 31999, 7)),
                    target_item: None,
                    items: vec![
                        ("Look".to_owned(), PopupAction::Look),
                        ("Attack".to_owned(), PopupAction::Attack(0x1000_0002)),
                        ("Message to Guide Alaric".to_owned(), PopupAction::MessagePlayer("Guide Alaric".to_owned())),
                        ("Invite to Party".to_owned(), PopupAction::InviteParty(0x1000_0002)),
                        ("Set Outfit".to_owned(), PopupAction::SetOutfit),
                        ("Cancel".to_owned(), PopupAction::Cancel),
                    ],
                });
            }
            "channels" => {
                let _ = net.tx.send(ClientMessage::RequestChannels);
                let _ = recv_and_apply(&net, &mut world, &pack);
                let _ = net.tx.send(ClientMessage::OpenChannel(5));
                let _ = recv_and_apply(&net, &mut world, &pack);
                console.active_tab = ConsoleTab::Channel(5);
                console.active_overlay = ActiveOverlay::Channels {
                    selected: 0,
                    private_name: String::new(),
                };
            }
            "hotkeys" => {
                console.config_snapshot.hotkeys[0] = crate::config::HotkeySlot {
                    text: "exura".to_owned(),
                    auto_send: true,
                };
                console.config_snapshot.hotkeys[1] = crate::config::HotkeySlot {
                    text: "utani hur".to_owned(),
                    auto_send: true,
                };
                console.active_overlay = ActiveOverlay::Hotkeys {
                    tab: 0,
                    selected: 0,
                };
            }
            "corpse" => {
                // Kill Watchman with repeated attacks/SD blasts, open corpse loot, and show Ignore List.
                for _ in 0..4 {
                    let _ = net.tx.send(ClientMessage::Attack(0x1000_0003));
                    let _ = recv_and_apply(&net, &mut world, &pack);
                }
                let _ = net.tx.send(ClientMessage::UseItem {
                    pos: Position::new(31997, 32001, 7),
                    item_id: 4240,
                    stack_pos: 1,
                    index: 1,
                });
                let _ = recv_and_apply(&net, &mut world, &pack);
                console.config_snapshot.ignored_players = vec!["Spammer".to_owned()];
                console.active_overlay = ActiveOverlay::IgnoreList {
                    input: String::new(),
                    selected: 0,
                };
            }
            _ => {
                console.show_vip = true;
                world.automap.add_mark(tibia_world::AutomapMark {
                    pos: Position::new(32000, 32000, 7),
                    icon: 0,
                    description: "Temple".to_owned(),
                });
                let _ = net.tx.send(ClientMessage::OpenChannel(5));
                let _ = recv_and_apply(&net, &mut world, &pack);
                if matches!(args.viewport, ViewportMode::ExtendedFogOfWar { .. }) {
                    for dir in [Direction::East, Direction::East, Direction::East] {
                        let _ = net.tx.send(ClientMessage::Walk(dir));
                        let _ = recv_and_apply(&net, &mut world, &pack);
                    }
                }
                let _ = net.tx.send(ClientMessage::Attack(0x1000_0003));
                let _ = recv_and_apply(&net, &mut world, &pack);
                world.tick(170);
                let _ = net.tx.send(ClientMessage::Talk {
                    mode: 1,
                    target: None,
                    channel: None,
                    text: "OT 7.72 client online!".to_owned(),
                });
                let _ = recv_and_apply(&net, &mut world, &pack);
            }
        }

        let mut renderer = SoftwareRenderer::new();
        let proj = ObliqueClassicProjection::new(assets.tile_size_px() as f32);
        let fb = if args.backend == RenderBackend::Vulkan {
            let (map_fb, ui_fb, spec, _) = renderer.render_composed_sized(
                &world,
                assets,
                &proj,
                args.viewport,
                args.visual_style,
                &console,
                1280,
                720,
            );
            match VulkanHeadlessPipeline::new() {
                Ok(mut pipe) => {
                    println!("vulkan adapter: {}", pipe.adapter_name());
                    pipe.render_composed_offscreen(map_fb, ui_fb, spec)?
                }
                Err(e) => {
                    eprintln!("Vulkan unavailable ({e}); using CPU composition");
                    let (cpu_fb, _) =
                        renderer.render(&world, assets, &proj, args.viewport, args.visual_style, &console);
                    cpu_fb
                }
            }
        } else {
            let (cpu_fb, _) =
                renderer.render(&world, assets, &proj, args.viewport, args.visual_style, &console);
            cpu_fb
        };
        if let Some(map_dir) = cfg_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            let _ = world.automap.save_to_dir(map_dir);
        }
        fb.save_png(&out_path)?;
        println!(
            "rendered {}x{} scene '{}' to {} (pos={},{},{}, style={:?}, chunks={})",
            fb.width,
            fb.height,
            args.headless_scene,
            out_path.display(),
            world.player.position.x,
            world.player.position.y,
            world.player.position.z,
            args.visual_style,
            world.map.chunk_count(),
        );
        net.shutdown();
        if let Some(srv) = demo_server {
            srv.stop();
        }
        return Ok(());
    }

    let res = ClientApp::run_in_game(
        world,
        &pack,
        assets,
        net,
        cfg,
        client_cfg,
        cfg_path,
        args.viewport,
        args.visual_style,
        args.backend,
    );
    if let Some(srv) = demo_server {
        srv.stop();
    }
    res
}
