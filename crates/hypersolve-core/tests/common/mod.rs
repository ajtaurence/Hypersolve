#![allow(dead_code)]

pub mod oracle;

use hypersolve_core::{Cube, Move, N_MOVES};

/// The states at each exact distance from solved (each layer sorted), by
/// breadth-first search.
pub fn sphere_layers(max_depth: usize) -> Vec<Vec<u128>> {
    let mut layers: Vec<Vec<u128>> = vec![vec![Cube::SOLVED.to_u128()]];
    for d in 0..max_depth {
        let current = &layers[d];
        let mut next: Vec<u128> = Vec::with_capacity(current.len() * N_MOVES);
        for &s in current {
            let c = Cube::from_bytes(s.to_le_bytes()).unwrap();
            next.extend(Move::all().map(|m| c.apply(m).to_u128()));
        }
        next.sort_unstable();
        next.dedup();
        let previous: &[u128] = if d > 0 { &layers[d - 1] } else { &[] };
        next.retain(|s| previous.binary_search(s).is_err() && current.binary_search(s).is_err());
        layers.push(next);
    }
    layers
}
