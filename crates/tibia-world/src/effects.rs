use tibia_protocol::Position;

/// Native fixed pool capacity for animated texts (`AnimatedTextEntry[200]` at `+0x073c`).
pub const MAX_ANIMATED_TEXTS: usize = 200;

/// Active tile magic effect (`0x83`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveMagicEffect {
    pub pos: Position,
    pub effect_id: u8,
    pub elapsed_ms: u32,
    pub duration_ms: u32,
}

/// Active floating animated text (`0x84`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveAnimatedText {
    pub pos: Position,
    pub color: u8,
    pub text: String,
    pub elapsed_ms: u32,
    pub duration_ms: u32,
}

/// Active distance projectile (`0x85`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveMissile {
    pub from: Position,
    pub to: Position,
    pub missile_id: u8,
    pub elapsed_ms: u32,
    pub duration_ms: u32,
}

/// Active overhead speech bubble (`0xAA` with position).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeechBubble {
    pub sender: String,
    pub pos: Position,
    pub text: String,
    pub elapsed_ms: u32,
    pub duration_ms: u32,
}

/// Timed visual effects rendered above the map and lightmap.
#[derive(Debug, Clone, Default)]
pub struct EffectsState {
    pub magic_effects: Vec<ActiveMagicEffect>,
    pub animated_texts: Vec<ActiveAnimatedText>,
    pub missiles: Vec<ActiveMissile>,
    pub speech_bubbles: Vec<SpeechBubble>,
}

impl EffectsState {
    pub fn push_magic_effect(&mut self, pos: Position, effect_id: u8) {
        self.magic_effects.push(ActiveMagicEffect {
            pos,
            effect_id,
            elapsed_ms: 0,
            duration_ms: 700,
        });
    }

    pub fn push_animated_text(&mut self, pos: Position, color: u8, text: String) {
        if self.animated_texts.len() >= MAX_ANIMATED_TEXTS {
            self.animated_texts.remove(0);
        }
        self.animated_texts.push(ActiveAnimatedText {
            pos,
            color,
            text,
            elapsed_ms: 0,
            duration_ms: 1100,
        });
    }

    pub fn push_missile(&mut self, from: Position, to: Position, missile_id: u8) {
        // Native 7.72 formula (`0x4bb0c0`): trunc(sqrt(sqrt(dx^2 + dy^2))) * 150, min 150ms.
        let dx = (to.x as i32 - from.x as i32) as f64;
        let dy = (to.y as i32 - from.y as i32) as f64;
        let dist_sq = dx * dx + dy * dy;
        let steps = dist_sq.sqrt().sqrt().trunc() as u32;
        let duration_ms = steps.max(1).saturating_mul(150);
        self.missiles.push(ActiveMissile {
            from,
            to,
            missile_id,
            elapsed_ms: 0,
            duration_ms,
        });
    }

    pub fn push_speech_bubble(&mut self, sender: String, pos: Position, text: String) {
        self.speech_bubbles.retain(|b| b.sender != sender);
        self.speech_bubbles.push(SpeechBubble {
            sender,
            pos,
            text,
            elapsed_ms: 0,
            duration_ms: 3500,
        });
    }

    /// Advances all effect timers and removes expired entries.
    pub fn tick(&mut self, dt_ms: u32) {
        for e in &mut self.magic_effects {
            e.elapsed_ms = e.elapsed_ms.saturating_add(dt_ms);
        }
        self.magic_effects.retain(|e| e.elapsed_ms < e.duration_ms);

        for t in &mut self.animated_texts {
            t.elapsed_ms = t.elapsed_ms.saturating_add(dt_ms);
        }
        self.animated_texts.retain(|t| t.elapsed_ms < t.duration_ms);

        for m in &mut self.missiles {
            m.elapsed_ms = m.elapsed_ms.saturating_add(dt_ms);
        }
        self.missiles.retain(|m| m.elapsed_ms < m.duration_ms);

        for b in &mut self.speech_bubbles {
            b.elapsed_ms = b.elapsed_ms.saturating_add(dt_ms);
        }
        self.speech_bubbles.retain(|b| b.elapsed_ms < b.duration_ms);
    }
}
