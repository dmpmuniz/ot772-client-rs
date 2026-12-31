use std::collections::HashMap;

use tibia_protocol::{Direction, Outfit, Position};

/// Classic Tibia 7.72 server/client beat quantum (`DAT_005c68a0`, 50 ms).
pub const GAME_BEAT_MS: u32 = 50;

/// Runtime state of a visible creature (player, NPC, or monster).
#[derive(Debug, Clone, PartialEq)]
pub struct Creature {
    pub id: u32,
    pub name: String,
    pub health_percent: u8,
    pub direction: Direction,
    pub outfit: Outfit,
    pub light_level: u8,
    pub light_color: u8,
    pub speed: u16,
    pub skull: u8,
    pub party: u8,
    pub pos: Position,
    /// Current pixel offset from destination tile center (decays linearly to 0).
    pub walk_offset_x: f32,
    pub walk_offset_y: f32,
    pub walk_start_x: f32,
    pub walk_start_y: f32,
    pub walk_elapsed_ms: u32,
    pub walk_duration_ms: u32,
    /// Step cooldown matching `FUN_0044bc70` (`3x` raw duration on diagonal steps).
    pub walk_cooldown_ms: u32,
}

impl Creature {
    /// Clears any active walk interpolation and step cooldown.
    pub fn cancel_walk(&mut self) {
        self.walk_offset_x = 0.0;
        self.walk_offset_y = 0.0;
        self.walk_start_x = 0.0;
        self.walk_start_y = 0.0;
        self.walk_elapsed_ms = 0;
        self.walk_duration_ms = 0;
        self.walk_cooldown_ms = 0;
    }

    /// Returns `true` while a walk slide or step cooldown is active.
    #[must_use]
    pub fn is_walking(&self) -> bool {
        self.walk_duration_ms > 0 || self.walk_cooldown_ms > 0
    }

    /// Starts linear walk interpolation matching `7.72/Tibia.exe` `FUN_0044bc70`.
    /// Floor changes and multi-tile jumps snap cleanly (`0x415d40`).
    pub fn start_walk(&mut self, from: Position, to: Position, ground_speed: u16) {
        let dx = to.x as i32 - from.x as i32;
        let dy = to.y as i32 - from.y as i32;
        let dz = to.z as i32 - from.z as i32;
        if dx != 0 || dy != 0 {
            let dir = match (dx.signum(), dy.signum()) {
                (0, -1) => Direction::North,
                (1, 0) => Direction::East,
                (0, 1) => Direction::South,
                (-1, 0) => Direction::West,
                (1, -1) => Direction::NorthEast,
                (1, 1) => Direction::SouthEast,
                (-1, 1) => Direction::SouthWest,
                (-1, -1) => Direction::NorthWest,
                _ => self.direction,
            };
            self.direction = dir;
        }
        self.pos = to;

        if dz != 0 || dx.abs() >= 2 || dy.abs() >= 2 || (dx == 0 && dy == 0) {
            self.cancel_walk();
            return;
        }

        let tile_speed = ground_speed.max(1) as u32;
        let speed = self.speed as u32;
        let raw_ms = if speed < 1 {
            1000
        } else {
            (tile_speed * 1000) / speed
        };
        // Quantize visual step duration to `GAME_BEAT_MS` (`((beat - 1 + raw) / beat) * beat`).
        let step_ms = raw_ms.div_ceil(GAME_BEAT_MS) * GAME_BEAT_MS;
        let step_ms = step_ms.max(GAME_BEAT_MS);

        // Cooldown applies the unquantized 3x penalty on diagonal steps (`FUN_0044bc70`).
        let cooldown_ms = if dx != 0 && dy != 0 {
            if speed < 1 {
                1000
            } else {
                (tile_speed * 3000) / speed
            }
        } else {
            step_ms
        };

        self.walk_start_x = (-dx as f32) * 32.0;
        self.walk_start_y = (-dy as f32) * 32.0;
        self.walk_offset_x = self.walk_start_x;
        self.walk_offset_y = self.walk_start_y;
        self.walk_elapsed_ms = 0;
        self.walk_duration_ms = step_ms;
        self.walk_cooldown_ms = cooldown_ms.max(step_ms);
    }

    /// Advances active walk interpolation by `dt_ms` milliseconds.
    pub fn tick(&mut self, dt_ms: u32) {
        if self.walk_duration_ms == 0 && self.walk_cooldown_ms == 0 {
            return;
        }
        self.walk_elapsed_ms = self.walk_elapsed_ms.saturating_add(dt_ms);
        if self.walk_elapsed_ms >= self.walk_duration_ms {
            self.walk_offset_x = 0.0;
            self.walk_offset_y = 0.0;
            self.walk_start_x = 0.0;
            self.walk_start_y = 0.0;
            if self.walk_elapsed_ms >= self.walk_cooldown_ms {
                self.walk_elapsed_ms = 0;
                self.walk_duration_ms = 0;
                self.walk_cooldown_ms = 0;
            }
        } else {
            let rem = 1.0 - (self.walk_elapsed_ms as f32 / self.walk_duration_ms as f32);
            self.walk_offset_x = self.walk_start_x * rem;
            self.walk_offset_y = self.walk_start_y * rem;
        }
    }

    /// Computes 0-based animation phase matching `7.72/Tibia.exe` `FUN_0044c0d0` (`Creatures.cpp:0xa3`).
    #[must_use]
    pub fn animation_phase(&self, available_phases: u8) -> u8 {
        if available_phases <= 1 {
            return 0;
        }
        let ox = self.walk_offset_x.round() as i32;
        let oy = self.walk_offset_y.round() as i32;
        if ox == 0 && oy == 0 {
            return 0;
        }
        let m = ox.abs().max(oy.abs());
        1 + (((m >> 3) % (available_phases as i32 - 1)) as u8)
    }
}

/// Cache of known creatures indexed by creature ID.
#[derive(Debug, Default, Clone)]
pub struct CreatureCache {
    entries: HashMap<u32, Creature>,
}

impl CreatureCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, creature: Creature) {
        self.entries.insert(creature.id, creature);
    }

    pub fn remove(&mut self, id: u32) -> Option<Creature> {
        self.entries.remove(&id)
    }

    #[must_use]
    pub fn get(&self, id: u32) -> Option<&Creature> {
        self.entries.get(&id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Creature> {
        self.entries.get_mut(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Creature> {
        self.entries.values()
    }

    pub fn tick(&mut self, dt_ms: u32) {
        for cr in self.entries.values_mut() {
            cr.tick(dt_ms);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_creature() -> Creature {
        Creature {
            id: 1,
            name: "Tester".to_owned(),
            health_percent: 100,
            direction: Direction::South,
            outfit: Outfit::default(),
            light_level: 0,
            light_color: 0,
            speed: 220,
            skull: 0,
            party: 0,
            pos: Position::new(100, 100, 7),
            walk_offset_x: 0.0,
            walk_offset_y: 0.0,
            walk_start_x: 0.0,
            walk_start_y: 0.0,
            walk_elapsed_ms: 0,
            walk_duration_ms: 0,
            walk_cooldown_ms: 0,
        }
    }

    #[test]
    fn walk_animation_phase_matches_fun_0044c0d0() {
        let mut c = sample_creature();
        assert_eq!(c.animation_phase(3), 0);

        c.start_walk(Position::new(100, 100, 7), Position::new(101, 100, 7), 150);
        assert_eq!(c.direction, Direction::East);
        assert_eq!(c.walk_offset_x, -32.0);
        // |32| >> 3 == 4; 4 % 2 == 0 => phase 1
        assert_eq!(c.animation_phase(3), 1);

        // Advance halfway (~16px remaining): |16| >> 3 == 2; 2 % 2 == 0 => phase 1; ~24px => 3 % 2 == 1 => phase 2
        let quarter = c.walk_duration_ms / 4;
        c.tick(quarter);
        assert_eq!(c.animation_phase(3), 2);

        // Decay completely to idle phase 0.
        c.tick(c.walk_cooldown_ms);
        assert_eq!(c.walk_offset_x, 0.0);
        assert_eq!(c.walk_offset_y, 0.0);
        assert_eq!(c.animation_phase(3), 0);
    }

    #[test]
    fn diagonal_walk_has_3x_cooldown_without_stretching_slide() {
        let mut ortho = sample_creature();
        ortho.start_walk(Position::new(100, 100, 7), Position::new(101, 100, 7), 150);
        let mut diag = sample_creature();
        diag.start_walk(Position::new(100, 100, 7), Position::new(101, 101, 7), 150);
        // Visual slide stays beat-quantized (50ms multiple) for smooth motion.
        assert_eq!(ortho.walk_duration_ms % GAME_BEAT_MS, 0);
        assert_eq!(diag.walk_duration_ms, ortho.walk_duration_ms);
        // Diagonal step cooldown matches unquantized `(ground_speed * 3000) / speed`.
        assert_eq!(diag.walk_cooldown_ms, (150 * 3000) / 220);
    }

    #[test]
    fn teleport_and_floor_change_snap_without_sliding() {
        let mut c = sample_creature();
        c.start_walk(Position::new(100, 100, 7), Position::new(101, 100, 7), 150);
        assert!(c.is_walking());

        // Floor change z=7 -> z=6 snaps immediately.
        c.start_walk(Position::new(101, 100, 7), Position::new(101, 99, 6), 150);
        assert!(!c.is_walking());
        assert_eq!(c.walk_offset_x, 0.0);
        assert_eq!(c.walk_offset_y, 0.0);
        assert_eq!(c.pos, Position::new(101, 99, 6));

        // Multi-tile teleport snaps immediately.
        c.start_walk(Position::new(101, 99, 6), Position::new(105, 99, 6), 150);
        assert!(!c.is_walking());
        assert_eq!(c.walk_offset_x, 0.0);
        assert_eq!(c.pos, Position::new(105, 99, 6));
        assert_eq!(c.direction, Direction::East);

        // cancel_walk clears active slide/cooldown.
        c.start_walk(Position::new(105, 99, 6), Position::new(106, 99, 6), 150);
        assert!(c.is_walking());
        c.cancel_walk();
        assert!(!c.is_walking());
        assert_eq!(c.walk_offset_x, 0.0);
        assert_eq!(c.walk_duration_ms, 0);
        assert_eq!(c.walk_cooldown_ms, 0);
    }
}
