use tibia_protocol::{
    ClientMessage, DemoServer772, Direction, GameClient, GameLoginMode, GameLoginRequest,
    LoginClient, LoginRequest, LoginResponse, NoExtraByteLookup, OTSERV_RSA_MODULUS,
    PACKET_TRACE_CAPACITY, PacketDirection, PacketWriter, Position, Profile760, Profile772,
    ProtocolProfile, RsaPrivateKey, RsaPublicKey, ServerMessage, XteaKey, decode_server_packet,
};

#[test]
fn xtea_matches_original_772_vector() {
    // Reference vector from go-tibia772/internal/network/infrastructure/crypto/xtea_test.go
    let key = XteaKey::from_bytes([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
    let mut block = *b"ABCDEFGH";
    key.encrypt_block(&mut block);
    assert_eq!(
        block,
        [0xca, 0xe7, 0x69, 0x7e, 0x00, 0x6e, 0xe9, 0x21]
    );
    key.decrypt_block(&mut block);
    assert_eq!(&block, b"ABCDEFGH");
}

#[test]
fn xtea_packet_wrap_unwrap_all_lengths() {
    let key = XteaKey::from_bytes([0x11; 16]);
    for len in 0..32 {
        let payload: Vec<u8> = (0..len).map(|i| i as u8).collect();
        let wrapped = key.wrap_packet(&payload);
        assert_eq!(wrapped.len() % 8, 0);
        let unwrapped = key.unwrap_packet(&wrapped).unwrap();
        assert_eq!(unwrapped, payload);
    }
}

#[test]
fn rsa_otserv_primes_match_modulus_and_roundtrip() {
    let priv_key = RsaPrivateKey::otserv_default();
    let pub_key = RsaPublicKey::otserv_default();

    let mut plain = [0u8; 128];
    plain[0] = 0x00;
    plain[1..17].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
    plain[17] = 0x42;

    let cipher = pub_key.encrypt_block_128(&plain).unwrap();
    let dec = priv_key.decrypt_block_128(&cipher).unwrap();
    assert_eq!(dec, plain);

    // Ensure standard modulus constant parses cleanly and equals pub_key derived from primes.
    let from_priv = priv_key.public_key();
    let cipher2 = from_priv.encrypt_block_128(&plain).unwrap();
    assert_eq!(cipher, cipher2);
    assert_eq!(OTSERV_RSA_MODULUS.len(), 309);
}

#[test]
fn full_772_tcp_loopback_login_walk_talk_logout() {
    let server = DemoServer772::start(GameLoginMode::OuterVersion).expect("start demo server");
    let profile = Profile772 {
        login_mode: GameLoginMode::OuterVersion,
    };
    let rsa = RsaPublicKey::otserv_default();

    let login_resp = LoginClient::authenticate(
        &server.login_addr.to_string(),
        &profile,
        &rsa,
        0x439D_5A33,
        0x4398_52BE,
        0x4450_C8D8,
        123456,
        "secret",
    )
    .expect("login authenticate");

    let (char_name, game_port) = match login_resp {
        LoginResponse::CharacterList {
            characters,
            premium_days,
            ..
        } => {
            assert_eq!(premium_days, 90);
            assert_eq!(characters.len(), 2);
            assert_eq!(characters[0].name, "Knight Demo");
            assert_eq!(characters[1].name, "Mage Demo");
            (characters[0].name.clone(), characters[0].port)
        }
        other => panic!("unexpected login response: {other:?}"),
    };

    let mut client = GameClient::connect(
        &format!("127.0.0.1:{game_port}"),
        &profile,
        &rsa,
        123456,
        &char_name,
        "secret",
        false,
    )
    .expect("game connect");

    let initial = client
        .recv_messages(&NoExtraByteLookup)
        .expect("recv initial snapshot");
    assert!(initial.iter().any(|m| matches!(m, ServerMessage::SelfAppear { .. })));
    assert!(initial.iter().any(|m| matches!(m, ServerMessage::MapDescription { .. })));
    assert!(initial.iter().any(|m| matches!(m, ServerMessage::PlayerStats(_))));
    assert!(initial.iter().any(|m| matches!(m, ServerMessage::WorldLight { .. })));

    // Walk East and verify map slice + creature move.
    client.send(&ClientMessage::Walk(Direction::East)).unwrap();
    let walked = client.recv_messages(&NoExtraByteLookup).unwrap();
    assert!(walked.iter().any(|m| matches!(m, ServerMessage::MapSlice { direction: Direction::East, .. })));
    assert!(walked.iter().any(|m| matches!(m, ServerMessage::MoveCreature { .. })));

    // Send Talk and verify echo.
    client
        .send(&ClientMessage::Talk {
            mode: 1,
            target: None,
            channel: None,
            text: "hello 7.72".to_owned(),
        })
        .unwrap();
    let talked = client.recv_messages(&NoExtraByteLookup).unwrap();
    assert!(talked.iter().any(|m| matches!(m, ServerMessage::Talk { text, .. } if text == "hello 7.72")));

    // Ping & Logout.
    client.send(&ClientMessage::Ping).unwrap();
    let pong = client.recv_messages(&NoExtraByteLookup).unwrap();
    assert_eq!(pong, vec![ServerMessage::Ping]);
    client.send(&ClientMessage::Logout).unwrap();

    server.stop();
}

#[test]
fn floor_change_up_and_down_shift_coordinates_correctly() {
    let features = Profile772::default().features();
    let mut pos = Position::new(32000, 32000, 7);

    // 0xBF (FloorChangeDown from z=7 -> z=8, x-1, y-1; floors 8, 9, 10 all empty).
    let mut w = PacketWriter::new();
    w.write_u8(0xBF);
    // 3 floors * 18 * 14 = 756 empty tiles -> skip 256, 256, 244 (0xFF 0xFF, 0xFF 0xFF, 0xF3 0xFF)
    w.write_bytes(&[0xFF, 0xFF, 0xFF, 0xFF, 0xF3, 0xFF]);
    let msgs = decode_server_packet(w.as_slice(), features, &NoExtraByteLookup, &mut pos).unwrap();
    assert_eq!(pos, Position::new(31999, 31999, 8));
    assert!(matches!(&msgs[0], ServerMessage::FloorChange { up: false, new_pos, .. } if *new_pos == pos));

    // 0xBE (FloorChangeUp from z=8 -> z=7, x+1, y+1; floors 5..=0 all empty).
    let mut w2 = PacketWriter::new();
    w2.write_u8(0xBE);
    // 6 floors * 252 = 1512 empty tiles -> 5*256 + 232 (0xE7 0xFF)
    w2.write_bytes(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xE7, 0xFF]);
    let msgs2 = decode_server_packet(w2.as_slice(), features, &NoExtraByteLookup, &mut pos).unwrap();
    assert_eq!(pos, Position::new(32000, 32000, 7));
    assert!(matches!(&msgs2[0], ServerMessage::FloorChange { up: true, new_pos, .. } if *new_pos == pos));
}

#[test]
fn decodes_real_server_auxiliary_opcodes() {
    let features = Profile772::default().features();
    let mut pos = Position::new(32000, 32000, 7);
    let mut w = PacketWriter::new();
    // 0x16 LoginWait
    w.write_u8(0x16);
    w.write_string("Queue full");
    w.write_u8(30);
    // 0x7D TradeOffer
    w.write_u8(0x7D);
    w.write_string("Alice");
    w.write_u8(1);
    w.write_u16(2854);
    // 0x7F TradeClose
    w.write_u8(0x7F);
    // 0xAB ChannelList
    w.write_u8(0xAB);
    w.write_u8(1);
    w.write_u16(4);
    w.write_string("Game-Chat");
    // 0xAC OpenChannel
    w.write_u8(0xAC);
    w.write_u16(4);
    w.write_string("Game-Chat");
    // 0xC8 OutfitDialog
    w.write_u8(0xC8);
    w.write_u16(128);
    w.write_bytes(&[78, 94, 114, 115]);
    w.write_u16(128);
    w.write_u16(134);

    let msgs = decode_server_packet(w.as_slice(), features, &NoExtraByteLookup, &mut pos).unwrap();
    assert_eq!(msgs.len(), 6);
    assert!(matches!(&msgs[0], ServerMessage::LoginWait { message, wait_seconds: 30 } if message == "Queue full"));
    assert!(matches!(&msgs[1], ServerMessage::TradeOffer { own: true, name, items } if name == "Alice" && items.len() == 1));
    assert!(matches!(&msgs[2], ServerMessage::TradeClose));
    assert!(matches!(&msgs[3], ServerMessage::ChannelList(ch) if ch == &[(4, "Game-Chat".to_owned())]));
    assert!(matches!(&msgs[4], ServerMessage::OpenChannel { id: 4, name } if name == "Game-Chat"));
    assert!(matches!(&msgs[5], ServerMessage::OutfitDialog { first_looktype: 128, last_looktype: 134, .. }));
}

#[test]
fn profile_760_encodes_plaintext_without_rsa() {
    let p760 = Profile760;
    let key = XteaKey::from_bytes([0; 16]);
    let login = LoginRequest {
        os_type: p760.os_type(),
        client_version: p760.client_version(),
        dat_signature: 1,
        spr_signature: 2,
        pic_signature: 3,
        xtea_key: key,
        account_number: 42,
        password: "pw".to_owned(),
    };
    let bytes = login.encode_plaintext();
    assert_eq!(bytes[0], 0x01);
    assert!(bytes.len() < 64);

    let game = GameLoginRequest {
        os_type: p760.os_type(),
        client_version: p760.client_version(),
        xtea_key: key,
        gamemaster: false,
        account_number: 42,
        character_name: "Hero".to_owned(),
        password: "pw".to_owned(),
    };
    let gbytes = game.encode_plaintext();
    assert_eq!(gbytes[0], 0x0A);
    assert!(gbytes.len() < 64);
}

struct TestDemoMeta;
impl tibia_protocol::ItemMetaLookup for TestDemoMeta {
    fn has_extra_byte(&self, item_id: u16) -> bool {
        item_id == 3031
    }
}

#[test]
fn demo_server_supports_containers_move_combat_fight_modes_and_autowalk() {
    let server = DemoServer772::start(GameLoginMode::OuterVersion).expect("start demo server");
    let profile = Profile772::default();
    let rsa = RsaPublicKey::otserv_default();
    let mut client = GameClient::connect(
        &server.game_addr.to_string(),
        &profile,
        &rsa,
        123456,
        "Knight Demo",
        "secret",
        false,
    )
    .expect("game connect");
    let _initial = client.recv_messages(&TestDemoMeta).unwrap();

    // Open backpack (slot 3, item 2854).
    client
        .send(&ClientMessage::UseItem {
            pos: Position::new(0xFFFF, 3, 0),
            item_id: 2854,
            stack_pos: 0,
            index: 0,
        })
        .unwrap();
    let open = client.recv_messages(&TestDemoMeta).unwrap();
    assert!(open.iter().any(|m| matches!(m, ServerMessage::ContainerOpen { cid: 0, name, items, .. } if name == "Backpack" && items.len() == 6)));

    // Move first item from backpack (0xFFFF, 0x40, 0) into head slot (0xFFFF, 1, 0).
    client
        .send(&ClientMessage::MoveItem {
            from: Position::new(0xFFFF, 0x40, 0),
            item_id: 3264,
            stack_pos: 0,
            to: Position::new(0xFFFF, 1, 0),
            count: 1,
        })
        .unwrap();
    let moved = client.recv_messages(&TestDemoMeta).unwrap();
    assert!(moved.iter().any(|m| matches!(m, ServerMessage::ContainerRemoveItem { cid: 0, slot: 0 })));
    assert!(moved.iter().any(|m| matches!(m, ServerMessage::InventorySetSlot { slot: 1, .. })));

    // Close container.
    client.send(&ClientMessage::CloseContainer(0)).unwrap();
    let closed = client.recv_messages(&TestDemoMeta).unwrap();
    assert_eq!(closed, vec![ServerMessage::ContainerClose { cid: 0 }]);

    // Set fight modes.
    client
        .send(&ClientMessage::SetFightModes {
            fight_mode: 2,
            chase_mode: 1,
            safe_mode: 0,
        })
        .unwrap();
    let fm = client.recv_messages(&TestDemoMeta).unwrap();
    assert!(fm.iter().any(|m| matches!(m, ServerMessage::TextMessage { text, .. } if text.contains("Balanced"))));

    // Attack Watchman -> square + missile + effect + floating text + HP update.
    client.send(&ClientMessage::Attack(0x1000_0003)).unwrap();
    let atk = client.recv_messages(&TestDemoMeta).unwrap();
    assert!(atk.iter().any(|m| matches!(m, ServerMessage::CreatureSquare { id: 0x1000_0003, .. })));
    assert!(atk.iter().any(|m| matches!(m, ServerMessage::DistanceShoot { missile_id: 3, .. })));
    assert!(atk.iter().any(|m| matches!(m, ServerMessage::MagicEffect { effect_id: 1, .. })));
    assert!(atk.iter().any(|m| matches!(m, ServerMessage::AnimatedText { text, .. } if text == "-37")));
    assert!(atk.iter().any(|m| matches!(m, ServerMessage::CreatureHealth { id: 0x1000_0003, .. })));

    // AutoWalk 2 tiles East (code 1).
    client.send(&ClientMessage::AutoWalk(vec![1, 1])).unwrap();
    let walked = client.recv_messages(&TestDemoMeta).unwrap();
    assert_eq!(
        walked
            .iter()
            .filter(|m| matches!(m, ServerMessage::MapSlice { direction: Direction::East, .. }))
            .count(),
        2
    );

    // Exercise OutfitDialog, Channels, Trade, and Stairs Up (z=7 -> z=6)
    client.send(&ClientMessage::RequestOutfit).unwrap();
    assert!(client.recv_messages(&TestDemoMeta).unwrap().iter().any(|m| matches!(m, ServerMessage::OutfitDialog { .. })));

    client.send(&ClientMessage::RequestChannels).unwrap();
    assert!(client.recv_messages(&TestDemoMeta).unwrap().iter().any(|m| matches!(m, ServerMessage::ChannelList(list) if list.len() == 3)));

    client.send(&ClientMessage::RequestTrade {
        pos: Position::new(0xFFFF, 0x40, 0),
        item_id: 3264,
        stack_pos: 0,
        player_id: 0x1000_0002,
    }).unwrap();
    assert!(client.recv_messages(&TestDemoMeta).unwrap().iter().any(|m| matches!(m, ServerMessage::TradeOffer { own: false, .. })));

    client.send(&ClientMessage::Logout).unwrap();
    server.stop();
}

#[test]
fn encodes_extended_772_client_opcodes() {
    let p = Position::new(32000, 32000, 7);
    assert_eq!(
        ClientMessage::RequestTrade {
            pos: p,
            item_id: 3280,
            stack_pos: 1,
            player_id: 0x1000_0002,
        }
        .encode()[0],
        0x7D
    );
    assert_eq!(
        ClientMessage::InspectTrade {
            counter_offer: true,
            index: 0,
        }
        .encode(),
        vec![0x7E, 1, 0]
    );
    assert_eq!(ClientMessage::AcceptTrade.encode(), vec![0x7F]);
    assert_eq!(ClientMessage::RejectTrade.encode(), vec![0x80]);
    assert_eq!(
        ClientMessage::RotateItem {
            pos: p,
            item_id: 2346,
            stack_pos: 1,
        }
        .encode()[0],
        0x85
    );
    assert_eq!(
        ClientMessage::EditTextResponse {
            window_id: 7,
            text: "hi".to_owned(),
        }
        .encode(),
        vec![0x89, 7, 0, 0, 0, 2, 0, b'h', b'i']
    );
    assert_eq!(
        ClientMessage::EditListResponse {
            kind: 1,
            window_id: 9,
            text: "a".to_owned(),
        }
        .encode(),
        vec![0x8A, 1, 9, 0, 0, 0, 1, 0, b'a']
    );
    assert_eq!(ClientMessage::CloseChannel(5).encode(), vec![0x99, 5, 0]);
    assert_eq!(
        ClientMessage::OpenPrivateChannel("Bob".to_owned()).encode(),
        vec![0x9A, 3, 0, b'B', b'o', b'b']
    );
    assert_eq!(ClientMessage::CreatePrivateChannel.encode(), vec![0xAA]);
    assert_eq!(ClientMessage::ChannelInvite("Bob".to_owned()).encode()[0], 0xAB);
    assert_eq!(ClientMessage::ChannelExclude("Bob".to_owned()).encode()[0], 0xAC);
    assert_eq!(ClientMessage::InviteParty(10).encode(), vec![0xA3, 10, 0, 0, 0]);
    assert_eq!(ClientMessage::JoinParty(10).encode(), vec![0xA4, 10, 0, 0, 0]);
    assert_eq!(ClientMessage::RevokePartyInvite(10).encode(), vec![0xA5, 10, 0, 0, 0]);
    assert_eq!(ClientMessage::PassPartyLeadership(10).encode(), vec![0xA6, 10, 0, 0, 0]);
    assert_eq!(ClientMessage::LeaveParty.encode(), vec![0xA7]);
    assert_eq!(ClientMessage::AddVip("Alaric".to_owned()).encode()[0], 0xDC);
    assert_eq!(ClientMessage::RemoveVip(2).encode(), vec![0xDD, 2, 0, 0, 0]);
    assert_eq!(ClientMessage::BugReport("ok".to_owned()).encode()[0], 0xE6);
}

#[test]
fn pro01_look_at_encodes_exact_9_bytes_for_772() {
    let encoded = ClientMessage::LookAt {
        pos: Position::new(32000, 32001, 7),
        item_id: 3280,
        stack_pos: 2,
    }
    .encode();
    // 0x8C, u16 x=32000 (0x00, 0x7D), u16 y=32001 (0x01, 0x7D), u8 z=7,
    // u16 item_id=3280 (0xD0, 0x0C), u8 stack_pos=2
    assert_eq!(encoded.len(), 9);
    assert_eq!(encoded, vec![0x8C, 0x00, 0x7D, 0x01, 0x7D, 7, 0xD0, 0x0C, 2]);
}

#[test]
fn pro02_otserv_rsa_modulus_encrypt_and_roundtrip() {
    let key = RsaPublicKey::otserv_default();
    let priv_key = RsaPrivateKey::otserv_default();
    let mod_bytes = key.modulus_bytes_be().expect("128-byte modulus");
    assert_eq!(mod_bytes.len(), 128);
    assert!(!OTSERV_RSA_MODULUS.is_empty());

    let mut plain = [0u8; 128];
    plain[0] = 0x00;
    plain[1..17].copy_from_slice(&[0x10; 16]);
    plain[17] = 0x42;
    let cipher1 = key.encrypt_block_128(&plain).expect("encrypt with otserv_default");
    let cipher2 = key.encrypt_block_128(&plain).expect("deterministic encrypt");
    assert_eq!(cipher1.len(), 128);
    assert_eq!(cipher1, cipher2);
    assert_ne!(cipher1, plain);
    let decrypted = priv_key.decrypt_block_128(&cipher1).expect("decrypt with otserv_default");
    assert_eq!(decrypted, plain);
}

#[test]
fn pro03_encodes_rule_violation_tx_opcodes() {
    assert_eq!(
        ClientMessage::ProcessRuleViolation("Alice".to_owned()).encode(),
        vec![0x9B, 5, 0, b'A', b'l', b'i', b'c', b'e']
    );
    assert_eq!(
        ClientMessage::CloseRuleViolation("Bob".to_owned()).encode(),
        vec![0x9C, 3, 0, b'B', b'o', b'b']
    );
    assert_eq!(ClientMessage::CancelRuleViolation.encode(), vec![0x9D]);
    assert_eq!(
        ClientMessage::RuleViolationAction {
            target_name: "Eve".to_owned(),
            reason: 3,
            action: 2,
            comment: "ok".to_owned(),
            statement_id: 0x0403_0201,
            ip_banishment: true,
        }
        .encode(),
        vec![
            0xE7, 3, 0, b'E', b'v', b'e', 3, 2, 2, 0, b'o', b'k', 0x01, 0x02, 0x03, 0x04, 1
        ]
    );
}

#[test]
fn pro04_pro05_decodes_gm_actions_and_talk_mode_6() {
    let features = Profile772::default().features();
    let mut pos = Position::new(32000, 32000, 7);
    let mut w = PacketWriter::new();

    // 0x0B GMActions (32 bytes)
    let expected_mask: [u8; 32] = std::array::from_fn(|i| (i as u8).wrapping_mul(3));
    w.write_u8(0x0B);
    w.write_bytes(&expected_mask);

    // 0xAA Talk with mode == 6 (TALK_GAMEMASTER_REQUEST: u32 report_time before text)
    w.write_u8(0xAA);
    w.write_u32(42);
    w.write_string("Reporter");
    w.write_u8(6);
    w.write_u32(12345);
    w.write_string("help please");

    let msgs = decode_server_packet(w.as_slice(), features, &NoExtraByteLookup, &mut pos).unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0], ServerMessage::GmActions(expected_mask));
    assert_eq!(
        msgs[1],
        ServerMessage::Talk {
            statement_id: 42,
            sender: "Reporter".to_owned(),
            mode: 6,
            channel: None,
            pos: None,
            report_time: Some(12345),
            text: "help please".to_owned(),
        }
    );
}

#[test]
fn pro06_write_map_area_skip_flush_roundtrip() {
    let features = Profile772::default().features();
    // Test empty floor-change runs around the 255/256 boundary (756 = 3 * 18 * 14).
    let tiles: Vec<Vec<tibia_protocol::MapThingData>> = vec![Vec::new(); 756];
    let mut w = PacketWriter::new();
    w.write_u8(0xBF);
    tibia_protocol::game::write_map_area(&mut w, &tiles, features, &NoExtraByteLookup);
    // 756 empty tiles -> skip 255 (+1=256), 255 (+1=256), 243 (+1=244) = 756
    assert_eq!(&w.as_slice()[1..], &[0xFF, 0xFF, 0xFF, 0xFF, 0xF3, 0xFF]);

    let mut pos = Position::new(32000, 32000, 7);
    let msgs = decode_server_packet(w.as_slice(), features, &NoExtraByteLookup, &mut pos).unwrap();
    assert!(matches!(&msgs[0], ServerMessage::FloorChange { up: false, tiles, .. } if tiles.len() == 756));
}

#[test]
fn pro07_login_response_decodes_update_opcodes() {
    let cases = vec![
        LoginResponse::UpdatePatch {
            file_num: 1,
            patch_size: 4096,
        },
        LoginResponse::UpdateFullFile {
            file_num: 2,
            file_size: 1_048_576,
        },
        LoginResponse::UpdateChunk {
            data: vec![0xDE, 0xAD, 0xBE, 0xEF],
        },
        LoginResponse::UpdateNeeded,
    ];
    for case in cases {
        let encoded = case.encode();
        let decoded = LoginResponse::decode(&encoded).expect("decode update login response");
        assert_eq!(decoded, case);
    }
}

#[test]
fn pro08_game_client_optional_packet_trace_ring_buffer() {
    let server = DemoServer772::start(GameLoginMode::OuterVersion).expect("start demo server");
    let profile = Profile772::default();
    let rsa = RsaPublicKey::otserv_default();
    let mut client = GameClient::connect(
        &server.game_addr.to_string(),
        &profile,
        &rsa,
        123456,
        "Knight Demo",
        "secret",
        false,
    )
    .expect("game connect");

    assert!(client.packet_trace().is_none());
    client.enable_packet_trace(true);
    let _initial = client.recv_messages(&TestDemoMeta).unwrap();
    let trace = client.packet_trace().expect("trace enabled");
    assert_eq!(trace.len(), 1);
    assert_eq!(trace[0].direction, PacketDirection::Rx);
    assert_eq!(trace[0].opcode, 0x0A);

    // Send 40 pings and recv 40 pongs (80 entries total) -> ring buffer caps at 64.
    for _ in 0..40 {
        client.send(&ClientMessage::Ping).unwrap();
        let _ = client.recv_messages(&TestDemoMeta).unwrap();
    }
    let trace = client.packet_trace().expect("trace enabled");
    assert_eq!(trace.len(), PACKET_TRACE_CAPACITY);
    assert_eq!(trace.back().unwrap().direction, PacketDirection::Rx);
    assert_eq!(trace.back().unwrap().opcode, 0x1E);

    client.clear_packet_trace();
    assert_eq!(client.packet_trace().unwrap().len(), 0);

    client.send(&ClientMessage::Logout).unwrap();
    server.stop();
}
