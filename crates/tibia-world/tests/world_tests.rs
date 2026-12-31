use tibia_protocol::{
    AwareRange, CreatureData, Direction, ItemStack, MapThingData, MapTileData, Outfit, Position,
    ServerMessage,
};
use tibia_world::{AmbientLight, LightGrid, LightSource, TileThing, WorldState};

#[test]
fn chunked_map_retains_fog_of_war_outside_live_range() {
    let mut world = WorldState::new(AwareRange::classic_772());
    let origin = Position::new(32000, 32000, 7);
    let far_west = Position::new(31992, 32000, 7); // dx = -8 (edge of live window)

    world.apply_message(ServerMessage::SelfAppear {
        player_id: 1,
        beat: 50,
        can_report_bugs: false,
    });
    world.apply_message(ServerMessage::MapDescription {
        origin,
        tiles: vec![
            MapTileData {
                pos: far_west,
                things: vec![MapThingData::Item(ItemStack::simple(106))],
            },
            MapTileData {
                pos: origin,
                things: vec![
                    MapThingData::Item(ItemStack::simple(103)),
                    MapThingData::Creature(CreatureData::Unknown {
                        remove_id: 0,
                        id: 1,
                        name: "Hero".to_owned(),
                        health_percent: 100,
                        direction: Direction::South,
                        outfit: Outfit::default(),
                        light_level: 0,
                        light_color: 0,
                        speed: 220,
                        skull: 0,
                        party: 0,
                    }),
                ],
            },
        ],
    });

    assert!(world.map.is_live(far_west, origin));

    // Walk east 2 tiles -> far_west leaves the live 18x14 window but stays in chunk cache!
    let p2 = origin.offset(2, 0);
    world.apply_message(ServerMessage::MapSlice {
        direction: Direction::East,
        new_pos: p2,
        tiles: vec![],
    });

    assert!(!world.map.is_live(far_west, p2));
    let retained = world.map.get_tile(far_west).expect("tile retained for Fog of War");
    assert_eq!(retained.things, vec![TileThing::Item(ItemStack::simple(106))]);
}

#[test]
fn light_grid_applies_radial_falloff_above_ambient() {
    let mut grid = LightGrid::new(
        10,
        10,
        AmbientLight {
            level: 60,
            color: 215,
        },
    );
    let ambient = grid.get(0, 0);
    grid.add_source(LightSource {
        tx: 5,
        ty: 5,
        intensity: 4,
        rgb: [255, 180, 80],
    });
    let center = grid.get(5, 5);
    let mid = grid.get(7, 5);
    assert!(center[0] > mid[0]);
    assert!(mid[0] > ambient[0]);
}

#[test]
fn move_creature_inserts_before_on_top_items() {
    use tibia_assets::{DatFile, DatSchema};

    // Build minimal synthetic 7.72 .dat: item 100 = Ground, item 101 = OnTop.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0x439D_5A33u32.to_le_bytes());
    bytes.extend_from_slice(&101u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    // Item 100: Ground (0x00, speed 100)
    bytes.extend_from_slice(&[0x00, 100, 0, 0xFF, 1, 1, 1, 1, 1, 1, 1, 1, 0]);
    // Item 101: OnTop (0x03)
    bytes.extend_from_slice(&[0x03, 0xFF, 1, 1, 1, 1, 1, 1, 1, 2, 0]);
    // Outfit 1, Effect 1, Missile 1
    for _ in 0..3 {
        bytes.extend_from_slice(&[0xFF, 1, 1, 1, 1, 1, 1, 1, 3, 0]);
    }
    let dat = DatFile::from_bytes(&bytes, DatSchema::Classic755To772).unwrap();

    let mut world = WorldState::new(AwareRange::classic_772());
    let from = Position::new(32000, 32000, 7);
    let to = Position::new(32001, 32000, 7);
    world.apply_message_with_dat(
        ServerMessage::MapDescription {
            origin: from,
            tiles: vec![
                MapTileData {
                    pos: from,
                    things: vec![
                        MapThingData::Item(ItemStack::simple(100)),
                        MapThingData::Creature(CreatureData::Unknown {
                            remove_id: 0,
                            id: 7,
                            name: "Hero".to_owned(),
                            health_percent: 100,
                            direction: Direction::East,
                            outfit: Outfit::default(),
                            light_level: 0,
                            light_color: 0,
                            speed: 220,
                            skull: 0,
                            party: 0,
                        }),
                    ],
                },
                MapTileData {
                    pos: to,
                    things: vec![
                        MapThingData::Item(ItemStack::simple(100)),
                        MapThingData::Item(ItemStack::simple(101)), // OnTop
                    ],
                },
            ],
        },
        Some(&dat),
    );
    world.apply_message_with_dat(
        ServerMessage::MoveCreature {
            from,
            stack_pos: 1,
            to,
        },
        Some(&dat),
    );
    let dest = world.map.get_tile(to).unwrap();
    assert_eq!(
        dest.things,
        vec![
            TileThing::Item(ItemStack::simple(100)),
            TileThing::Item(ItemStack::simple(101)),
            TileThing::Creature(7),
        ]
    );
}

#[test]
fn add_object_orders_common_items_lifo_after_creatures_and_move_never_moves_items() {
    use tibia_assets::{DatFile, DatSchema};

    // Item 100 = Ground (0x00), 101 = OnTop (0x03), 102 = Common A, 103 = Common B
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0x439D_5A33u32.to_le_bytes());
    bytes.extend_from_slice(&103u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&[0x00, 100, 0, 0xFF, 1, 1, 1, 1, 1, 1, 1, 1, 0]);
    bytes.extend_from_slice(&[0x03, 0xFF, 1, 1, 1, 1, 1, 1, 1, 2, 0]);
    bytes.extend_from_slice(&[0xFF, 1, 1, 1, 1, 1, 1, 1, 3, 0]);
    bytes.extend_from_slice(&[0xFF, 1, 1, 1, 1, 1, 1, 1, 4, 0]);
    for _ in 0..3 {
        bytes.extend_from_slice(&[0xFF, 1, 1, 1, 1, 1, 1, 1, 5, 0]);
    }
    let dat = DatFile::from_bytes(&bytes, DatSchema::Classic755To772).unwrap();

    let mut world = WorldState::new(AwareRange::classic_772());
    let p = Position::new(32000, 32000, 7);
    let q = Position::new(32001, 32000, 7);
    world.apply_message_with_dat(
        ServerMessage::CreateOnMap {
            pos: p,
            thing: MapThingData::Item(ItemStack::simple(100)),
        },
        Some(&dat),
    );
    world.apply_message_with_dat(
        ServerMessage::CreateOnMap {
            pos: p,
            thing: MapThingData::Item(ItemStack::simple(102)),
        },
        Some(&dat),
    );
    world.apply_message_with_dat(
        ServerMessage::CreateOnMap {
            pos: p,
            thing: MapThingData::Item(ItemStack::simple(103)),
        },
        Some(&dat),
    );
    world.apply_message_with_dat(
        ServerMessage::CreateOnMap {
            pos: p,
            thing: MapThingData::Item(ItemStack::simple(101)),
        },
        Some(&dat),
    );
    world.apply_message_with_dat(
        ServerMessage::CreateOnMap {
            pos: p,
            thing: MapThingData::Creature(CreatureData::Unknown {
                remove_id: 0,
                id: 9,
                name: "NPC".to_owned(),
                health_percent: 100,
                direction: Direction::South,
                outfit: Outfit::default(),
                light_level: 0,
                light_color: 0,
                speed: 180,
                skull: 0,
                party: 0,
            }),
        },
        Some(&dat),
    );

    // Exact 0x4b88f0 order: Ground(100), OnTop(101), Creature(9), CommonNewest(103), CommonOldest(102)
    assert_eq!(
        world.map.get_tile(p).unwrap().things,
        vec![
            TileThing::Item(ItemStack::simple(100)),
            TileThing::Item(ItemStack::simple(101)),
            TileThing::Creature(9),
            TileThing::Item(ItemStack::simple(103)),
            TileThing::Item(ItemStack::simple(102)),
        ]
    );

    // Mismatched stack_pos (0 = ground!) must NEVER move the static ground item to q.
    world.apply_message_with_dat(
        ServerMessage::MoveCreature {
            from: p,
            stack_pos: 0,
            to: q,
        },
        Some(&dat),
    );
    assert_eq!(
        world.map.get_tile(p).unwrap().things[0],
        TileThing::Item(ItemStack::simple(100))
    );
    assert_eq!(
        world.map.get_tile(q).unwrap().things,
        vec![TileThing::Creature(9)]
    );
}

#[test]
fn pathfinding_routes_around_wall_using_autowalk_codes() {
    use tibia_assets::{DatFile, DatSchema};
    use tibia_world::find_path;

    // Item 100 = Ground, item 101 = NotWalkable wall
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0x439D_5A33u32.to_le_bytes());
    bytes.extend_from_slice(&101u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&[0x00, 100, 0, 0xFF, 1, 1, 1, 1, 1, 1, 1, 1, 0]);
    bytes.extend_from_slice(&[0x0C, 0xFF, 1, 1, 1, 1, 1, 1, 1, 2, 0]);
    for _ in 0..3 {
        bytes.extend_from_slice(&[0xFF, 1, 1, 1, 1, 1, 1, 1, 3, 0]);
    }
    let dat = DatFile::from_bytes(&bytes, DatSchema::Classic755To772).unwrap();

    let mut world = WorldState::new(AwareRange::classic_772());
    for y in 0..=4 {
        for x in 0..=4 {
            let p = Position::new(x, y, 7);
            let t = world.map.get_tile_mut(p);
            t.push(TileThing::Item(ItemStack::simple(100)), 1);
            // Vertical wall blocking x=2 for y=0..=2.
            if x == 2 && y <= 2 {
                t.push(TileThing::Item(ItemStack::simple(101)), 1);
            }
        }
    }

    let path = find_path(&world.map, Some(&dat), Position::new(1, 1, 7), Position::new(3, 1, 7), 20)
        .expect("path around wall");
    assert!(!path.is_empty());
    // Follow path steps and verify we never touch a wall and land on goal.
    let mut cur = Position::new(1, 1, 7);
    for code in path {
        let (dx, dy) = match code {
            1 => (1, 0),
            2 => (1, -1),
            3 => (0, -1),
            4 => (-1, -1),
            5 => (-1, 0),
            6 => (-1, 1),
            7 => (0, 1),
            8 => (1, 1),
            _ => panic!("invalid autowalk dir {code}"),
        };
        cur = cur.offset(dx, dy);
        assert!(!(cur.x == 2 && cur.y <= 2), "walked through wall at {cur:?}");
    }
    assert_eq!(cur, Position::new(3, 1, 7));
}

#[test]
fn effects_expire_after_duration() {
    let mut world = WorldState::new(AwareRange::classic_772());
    let p = Position::new(32000, 32000, 7);
    world.apply_message(ServerMessage::MagicEffect { pos: p, effect_id: 1 });
    world.apply_message(ServerMessage::AnimatedText {
        pos: p,
        color: 180,
        text: "-37".to_owned(),
    });
    world.apply_message(ServerMessage::DistanceShoot {
        from: p,
        to: p.offset(2, 0),
        missile_id: 3,
    });
    world.apply_message(ServerMessage::Talk {
        statement_id: 1,
        sender: "Hero".to_owned(),
        mode: 1,
        channel: None,
        pos: Some(p),
        report_time: None,
        text: "Hi".to_owned(),
    });

    world.tick(400);
    assert!(world.effects.missiles.is_empty());
    assert_eq!(world.effects.magic_effects.len(), 1);
    world.tick(400);
    assert!(world.effects.magic_effects.is_empty());
    assert_eq!(world.effects.animated_texts.len(), 1);
    world.tick(400);
    assert!(world.effects.animated_texts.is_empty());
    assert_eq!(world.effects.speech_bubbles.len(), 1);
    world.tick(2500);
    assert!(world.effects.speech_bubbles.is_empty());
}

#[test]
fn handles_vip_channels_trade_outfit_text_and_automap_roundtrip() {
    use std::time::{SystemTime, UNIX_EPOCH};
    use tibia_world::{AutomapMark, AutomapStore};

    let mut world = WorldState::new(AwareRange::classic_772());

    // VIP
    world.apply_message(ServerMessage::VipAdd {
        id: 10,
        name: "Guide Alaric".to_owned(),
        online: false,
    });
    world.apply_message(ServerMessage::VipStatus {
        id: 10,
        online: true,
    });
    assert!(world.player.vips.get(&10).is_some_and(|v| v.online));

    // Channels + routed Talk
    world.apply_message(ServerMessage::ChannelList(vec![(5, "Game-Chat".to_owned())]));
    world.apply_message(ServerMessage::OpenChannel {
        id: 5,
        name: "Game-Chat".to_owned(),
    });
    world.apply_message(ServerMessage::Talk {
        statement_id: 1,
        sender: "Alaric".to_owned(),
        mode: 7,
        channel: Some(5),
        pos: None,
        report_time: None,
        text: "Welcome!".to_owned(),
    });
    assert_eq!(world.player.channels[0].messages.len(), 1);
    assert!(world.player.channels[0].unread);

    // Private message auto-creates private tab
    world.apply_message(ServerMessage::Talk {
        statement_id: 2,
        sender: "Bob".to_owned(),
        mode: 4,
        channel: None,
        pos: None,
        report_time: None,
        text: "Hey".to_owned(),
    });
    assert_eq!(world.player.channels.len(), 2);
    assert_eq!(world.player.channels[1].private_target.as_deref(), Some("Bob"));

    // Trade
    world.apply_message(ServerMessage::TradeOffer {
        own: true,
        name: "Knight".to_owned(),
        items: vec![ItemStack::simple(3264)],
    });
    world.apply_message(ServerMessage::TradeOffer {
        own: false,
        name: "Alaric".to_owned(),
        items: vec![ItemStack::simple(3280)],
    });
    assert_eq!(world.trade.as_ref().unwrap().counter_items[0].id, 3280);
    world.apply_message(ServerMessage::TradeClose);
    assert!(world.trade.is_none());

    // OutfitDialog & EditText
    world.apply_message(ServerMessage::OutfitDialog {
        current: Outfit::default(),
        first_looktype: 128,
        last_looktype: 134,
    });
    assert!(world.outfit_dialog.is_some());
    world.apply_message(ServerMessage::EditText {
        window_id: 3,
        item_id: 2815,
        max_len: 500,
        text: "Lore".to_owned(),
        writer: "Alaric".to_owned(),
    });
    assert_eq!(world.text_dialog.as_ref().unwrap().text, "Lore");

    // Native Tibia 7.72 %03d%03d%02d.map roundtrip (including color 0 = pure black!)
    let mut store = AutomapStore::new();
    let p0 = Position::new(32005, 32011, 7); // 12512507.map (col=5, row=11)
    let p1 = Position::new(32035, 31999, 6); // 12512406.map
    store.record_tile_with_cost(p0, 0, 120);
    store.record_tile_with_cost(p1, 24, 255);
    store.add_mark(AutomapMark {
        pos: p0,
        icon: 5,
        description: "Temple".to_owned(),
    });
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("tibia_automap_test_{nonce}"));
    store.save_to_dir(&dir).unwrap();
    let map_path = dir.join("12512507.map");
    let raw = std::fs::read(&map_path).unwrap();
    // 65536 colors + 65536 costs + 4 mark_count + (4+4+4+2+6) mark
    assert_eq!(raw.len(), 65536 * 2 + 4 + 20);
    let idx = (p0.x as usize & 0xFF) * 256 + (p0.y as usize & 0xFF);
    assert_eq!(idx, 5 * 256 + 11);
    assert_eq!(raw[idx], 0);
    assert_eq!(raw[65536 + idx], 120);
    let loaded = AutomapStore::load_from_dir(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(loaded.color_at(p0), Some(0));
    assert_eq!(loaded.cost_at(p0), 120);
    assert_eq!(loaded.color_at(p1), Some(24));
    assert_eq!(loaded.cost_at(p1), 255);
    assert_eq!(loaded.color_at(Position::new(32001, 32000, 7)), None);
    assert_eq!(loaded.marks.len(), 1);
    assert_eq!(loaded.marks[0].description, "Temple");
}
