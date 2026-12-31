use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

use tibia_assets::{DatFile, ThingCategory, ThingId};
use tibia_protocol::Position;

use crate::automap::{AUTOMAP_BLOCKED_COST, AUTOMAP_UNEXPLORED_COST};
use crate::map::{ChunkedMapCache, TileThing};

/// Search half-window matching `Tibia.exe` `0x4bee00` (`Array2D<PathField>` `[-111..=111]`, `223x223`).
pub const PATHFIND_GRID_BOUND: i32 = 111;
/// Maximum number of steps emitted per `AutoWalk` (`0x64`) packet (`0x4bee00`).
pub const PATHFIND_MAX_STEPS_OUT: usize = 10;

/// Classic Tibia `AutoWalk` (`0x64`) direction codes with **`1:3` orthogonal:diagonal** cost ratio
/// matching `FindPath` (`0x4bee00`).
/// `(dx, dy, code, cost_multiplier)`: `1=E, 2=NE, 3=N, 4=NW, 5=W, 6=SW, 7=S, 8=SE`.
const DIRS: [(i32, i32, u8, i32); 8] = [
    (1, 0, 1, 1),
    (1, -1, 2, 3),
    (0, -1, 3, 1),
    (-1, -1, 4, 3),
    (-1, 0, 5, 1),
    (-1, 1, 6, 3),
    (0, 1, 7, 1),
    (1, 1, 8, 3),
];

#[derive(Eq, PartialEq)]
struct Node {
    f_score: i32,
    g_score: i32,
    pos: Position,
}

impl Ord for Node {
    fn cmp(&self, other: &Self) -> Ordering {
        other.f_score.cmp(&self.f_score)
    }
}

impl PartialOrd for Node {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Returns tile traversal cost (`1..=250`), or `None` if blocked (`AUTOMAP_BLOCKED_COST = 0xFF`).
fn tile_cost(map: &ChunkedMapCache, dat: Option<&DatFile>, pos: Position) -> Option<i32> {
    let tile = map.get_tile(pos)?;
    let mut has_ground = false;
    let mut cost = AUTOMAP_UNEXPLORED_COST as i32; // 0xFA default when no ground_speed
    for th in &tile.things {
        match *th {
            TileThing::Creature(_) => return None,
            TileThing::Item(it) => {
                if let Some(dat) = dat
                    && let Some(meta) = dat.get(ThingCategory::Item, ThingId(it.id as u32))
                {
                    if let Some(spd) = meta.flags.ground_speed {
                        has_ground = true;
                        cost = (spd as i32).clamp(1, AUTOMAP_UNEXPLORED_COST as i32);
                    }
                    if meta.flags.not_walkable || meta.flags.not_pathable {
                        return None;
                    }
                } else {
                    has_ground = true;
                }
            }
        }
    }
    if !has_ground || cost >= AUTOMAP_BLOCKED_COST as i32 {
        None
    } else {
        Some(cost)
    }
}

fn heuristic(a: Position, b: Position) -> i32 {
    let dx = (a.x as i32 - b.x as i32).abs();
    let dy = (a.y as i32 - b.y as i32).abs();
    // Consistent lower-bound heuristic for 1:3 orthogonal:diagonal ratio (unit cost = 1).
    dx + dy
}

/// Bounded A* pathfinder returning classic Tibia `AutoWalk` (`0x64`) direction bytes.
/// Uses `1:3` orthogonal:diagonal cost ratio, integrates `DatFile` `ground_speed`,
/// respects the `223x223` (`[-111..=111]`) grid bound, and caps output at 10 steps per send.
#[must_use]
pub fn find_path(
    map: &ChunkedMapCache,
    dat: Option<&DatFile>,
    start: Position,
    goal: Position,
    max_steps: usize,
) -> Option<Vec<u8>> {
    if start.z != goal.z || start == goal {
        return None;
    }
    let dx_goal = (goal.x as i32 - start.x as i32).abs();
    let dy_goal = (goal.y as i32 - start.y as i32).abs();
    if dx_goal > PATHFIND_GRID_BOUND || dy_goal > PATHFIND_GRID_BOUND {
        return None;
    }
    let _ = tile_cost(map, dat, goal)?;

    let step_limit = max_steps.min(PATHFIND_MAX_STEPS_OUT);
    if step_limit == 0 {
        return None;
    }

    let mut open = BinaryHeap::new();
    let mut came_from: HashMap<Position, (Position, u8)> = HashMap::new();
    let mut g_scores: HashMap<Position, i32> = HashMap::new();

    g_scores.insert(start, 0);
    open.push(Node {
        f_score: heuristic(start, goal),
        g_score: 0,
        pos: start,
    });

    let max_expanded = step_limit.saturating_mul(64).max(256);
    let mut expanded = 0usize;

    while let Some(cur) = open.pop() {
        if cur.pos == goal {
            let mut path = Vec::new();
            let mut p = goal;
            while let Some(&(prev, dir)) = came_from.get(&p) {
                path.push(dir);
                p = prev;
            }
            path.reverse();
            if path.len() > step_limit {
                path.truncate(step_limit);
            }
            return Some(path);
        }
        expanded += 1;
        if expanded > max_expanded {
            return None;
        }
        if cur.g_score > *g_scores.get(&cur.pos).unwrap_or(&i32::MAX) {
            continue;
        }

        for (dx, dy, dir_code, mult) in DIRS {
            let nx = cur.pos.x as i32 + dx;
            let ny = cur.pos.y as i32 + dy;
            if nx < 0 || ny < 0 || nx > u16::MAX as i32 || ny > u16::MAX as i32 {
                continue;
            }
            if (nx - start.x as i32).abs() > PATHFIND_GRID_BOUND
                || (ny - start.y as i32).abs() > PATHFIND_GRID_BOUND
            {
                continue;
            }
            let next = Position::new(nx as u16, ny as u16, start.z);
            let Some(step_base) = tile_cost(map, dat, next) else {
                continue;
            };
            let tentative_g = cur.g_score.saturating_add(step_base.saturating_mul(mult));
            if tentative_g < *g_scores.get(&next).unwrap_or(&i32::MAX) {
                came_from.insert(next, (cur.pos, dir_code));
                g_scores.insert(next, tentative_g);
                open.push(Node {
                    f_score: tentative_g.saturating_add(heuristic(next, goal)),
                    g_score: tentative_g,
                    pos: next,
                });
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::TileThing;
    use tibia_protocol::{AwareRange, ItemStack};

    #[test]
    fn rejects_goal_outside_223x223_window() {
        let map = ChunkedMapCache::new(AwareRange::classic_772());
        let start = Position::new(1000, 1000, 7);
        let far = Position::new(1112, 1000, 7); // dx = 112 > 111
        assert_eq!(find_path(&map, None, start, far, 10), None);
    }

    #[test]
    fn caps_output_path_at_10_steps() {
        let mut map = ChunkedMapCache::new(AwareRange::classic_772());
        for x in 0..=15u16 {
            map.get_tile_mut(Position::new(x, 0, 7))
                .push(TileThing::Item(ItemStack::simple(100)), 1);
        }
        let path = find_path(&map, None, Position::new(0, 0, 7), Position::new(14, 0, 7), 20)
            .expect("path found");
        assert_eq!(path.len(), PATHFIND_MAX_STEPS_OUT);
        assert!(path.iter().all(|&d| d == 1));
    }
}
