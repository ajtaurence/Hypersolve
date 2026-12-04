//! A bijection between reachable states and `0..N_STATES`, used for uniform random
//! states and compact keys.

use crate::a4::A4;
use crate::cube::Cube;

/// The number of reachable states: 15!/2 · 4^15 · 3^14.
pub const N_STATES: u128 = 3_357_894_533_384_932_272_635_904_000;

const N_PERM: u64 = 653_837_184_000; // 15!/2
const N_K4: u64 = 1 << 30; // 4^15
const N_C3: u64 = 4_782_969; // 3^14

const fn factorial(n: u64) -> u64 {
    if n == 0 { 1 } else { n * factorial(n - 1) }
}

/// Rank of an even permutation of 15 elements in `0..15!/2`.
fn rank_even_perm(perm: &[u8; 15]) -> u64 {
    // Lehmer digits of the first 13 entries determine the last two by parity.
    let mut rank = 0;
    for i in 0..13 {
        let smaller = perm[i + 1..].iter().filter(|&&x| x < perm[i]).count() as u64;
        rank += smaller * (factorial(14 - i as u64) / 2);
    }
    rank
}

fn unrank_even_perm(mut rank: u64) -> [u8; 15] {
    let mut remaining: Vec<u8> = (0..15).collect();
    let mut perm = [0; 15];
    for (i, slot) in perm.iter_mut().enumerate().take(13) {
        let weight = factorial(14 - i as u64) / 2;
        let digit = (rank / weight) as usize;
        rank %= weight;
        *slot = remaining.remove(digit);
    }
    perm[13] = remaining[0];
    perm[14] = remaining[1];
    let inversions: usize = (0..15)
        .map(|i| (i + 1..15).filter(|&j| perm[j] < perm[i]).count())
        .sum();
    if inversions % 2 == 1 {
        perm.swap(13, 14);
    }
    perm
}

impl Cube {
    /// The index of this state in `0..N_STATES`.
    pub fn index(&self) -> u128 {
        let perm: [u8; 15] = std::array::from_fn(|p| self.piece_at(p as u8));
        let mut k4 = 0u64;
        let mut c3 = 0u64;
        for p in (0..15).rev() {
            let o = self.orientation_at(p);
            k4 = k4 * 4 + u64::from(o.k4());
            if p < 14 {
                c3 = c3 * 3 + u64::from(o.c3());
            }
        }
        (u128::from(rank_even_perm(&perm)) * u128::from(N_K4) + u128::from(k4)) * u128::from(N_C3)
            + u128::from(c3)
    }

    /// The state with index `index`. Returns `None` if `index >= N_STATES`.
    pub fn from_index(index: u128) -> Option<Cube> {
        if index >= N_STATES {
            return None;
        }
        let mut c3 = (index % u128::from(N_C3)) as u64;
        let rest = index / u128::from(N_C3);
        let mut k4 = (rest % u128::from(N_K4)) as u64;
        let perm = unrank_even_perm((rest / u128::from(N_K4)) as u64);
        debug_assert!(u128::from(N_PERM) > rest / u128::from(N_K4));

        let mut pieces = [15; 16];
        let mut orientations = [A4::IDENTITY; 16];
        let mut c3_sum = 0;
        for p in 0..15 {
            pieces[p] = perm[p];
            let c = if p < 14 {
                let c = (c3 % 3) as u8;
                c3 /= 3;
                c
            } else {
                (3 - c3_sum % 3) % 3
            };
            c3_sum += c;
            orientations[p] = A4::from_parts((k4 % 4) as u8, c);
            k4 /= 4;
        }
        Some(Cube::from_parts(pieces, orientations).expect("index decodes to a valid state"))
    }

    /// A uniformly random state.
    pub fn random<R: rand::Rng + ?Sized>(rng: &mut R) -> Cube {
        Cube::from_index(rng.random_range(0..N_STATES)).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_count() {
        assert_eq!(
            N_STATES,
            u128::from(N_PERM) * u128::from(N_K4) * u128::from(N_C3)
        );
        assert_eq!(u128::from(N_PERM), u128::from(factorial(15)) / 2);
    }

    #[test]
    fn index_round_trips() {
        assert_eq!(Cube::SOLVED.index(), 0);
        for i in [0, 1, 2, 12345, N_STATES / 3, N_STATES - 1] {
            let c = Cube::from_index(i).unwrap();
            assert_eq!(c.index(), i);
        }
        assert!(Cube::from_index(N_STATES).is_none());
    }
}
