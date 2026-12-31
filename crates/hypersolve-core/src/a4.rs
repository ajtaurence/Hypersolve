//! The alternating group A4: the 12 orientations of a piece.
//!
//! A piece's orientation is a rotation fixing the reference vertex, which permutes the
//! four axes evenly. A4 has the normal Klein subgroup K4 with quotient C3, and every
//! element is uniquely `k ∘ c` with `k ∈ K4` and `c` in the cyclic subgroup
//! `{id, (0 1 2), (0 2 1)}` fixing the W axis. The index is `4·c + k`, so the low two
//! bits are the K4 part and the high bits the C3 part.
//!
//! Choosing the complement that fixes W makes "K4 part = 0" mean "the piece's I/O
//! sticker lies on the W axis" (position frames never move the W axis). Those states
//! form the subgroup H1, which 44 of the 92 generators preserve.

use std::fmt;

/// Axis permutations of K4, in index order.
const K4_PERMS: [[u8; 4]; 4] = [[0, 1, 2, 3], [1, 0, 3, 2], [2, 3, 0, 1], [3, 2, 1, 0]];

/// The C3 complement `{id, (0 1 2), (0 2 1)}` (fixing axis W), in index order.
const C3_PERMS: [[u8; 4]; 3] = [[0, 1, 2, 3], [1, 2, 0, 3], [2, 0, 1, 3]];

/// `a ∘ b` on axis permutations (apply `b` first).
const fn compose_perm(a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
    [
        a[b[0] as usize],
        a[b[1] as usize],
        a[b[2] as usize],
        a[b[3] as usize],
    ]
}

const fn perm_eq(a: [u8; 4], b: [u8; 4]) -> bool {
    a[0] == b[0] && a[1] == b[1] && a[2] == b[2] && a[3] == b[3]
}

/// Axis permutation of each A4 element, by index.
const PERMS: [[u8; 4]; 12] = {
    let mut perms = [[0; 4]; 12];
    let mut i = 0;
    while i < 12 {
        perms[i] = compose_perm(K4_PERMS[i % 4], C3_PERMS[i / 4]);
        i += 1;
    }
    perms
};

const fn index_of(p: [u8; 4]) -> Option<u8> {
    let mut i = 0;
    while i < 12 {
        if perm_eq(PERMS[i], p) {
            return Some(i as u8);
        }
        i += 1;
    }
    None
}

/// `MUL[a][b]` is the index of `a ∘ b`.
pub const MUL: [[u8; 12]; 12] = {
    let mut table = [[0; 12]; 12];
    let mut a = 0;
    while a < 12 {
        let mut b = 0;
        while b < 12 {
            table[a][b] = match index_of(compose_perm(PERMS[a], PERMS[b])) {
                Some(i) => i,
                None => panic!("A4 is not closed"),
            };
            b += 1;
        }
        a += 1;
    }
    table
};

/// `INV[a]` is the index of `a⁻¹`.
pub(crate) const INV: [u8; 12] = {
    let mut table = [0; 12];
    let mut a = 0;
    while a < 12 {
        let mut b = 0;
        while b < 12 {
            if MUL[a][b] == 0 {
                table[a] = b as u8;
            }
            b += 1;
        }
        a += 1;
    }
    table
};

/// `K4_ROT[4·c + k]` is the K4 part of `c ∘ k ∘ c⁻¹` (conjugating K4 by the C3
/// element `c`). With it, `(k₁∘c₁)(k₂∘c₂) = (k₁ ⊕ K4_ROT[4·c₁ + k₂]) ∘ (c₁ + c₂)`, which
/// SIMD kernels evaluate with two 16-entry byte shuffles. Entries 12..16 are padding.
pub(crate) const K4_ROT: [u8; 16] = {
    let mut t = [0; 16];
    let mut c = 0;
    while c < 3 {
        let mut k = 0;
        while k < 4 {
            let cc = A4::from_parts(0, c as u8);
            t[c * 4 + k] = cc.mul(A4::from_parts(k as u8, 0)).mul(cc.inverse()).k4();
            k += 1;
        }
        c += 1;
    }
    t
};

/// `C3_ADD[4·c₁ + c₂] = (c₁ + c₂) mod 3`.
pub(crate) const C3_ADD: [u8; 16] = {
    let mut t = [0; 16];
    let mut i = 0;
    while i < 12 {
        if i % 4 < 3 {
            t[i] = ((i / 4 + i % 4) % 3) as u8;
        }
        i += 1;
    }
    t
};

/// An element of A4.
#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
#[repr(transparent)]
pub struct A4(u8);

impl fmt::Debug for A4 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "A4({})", self.0)
    }
}

impl A4 {
    pub const IDENTITY: A4 = A4(0);

    /// All 12 elements in index order.
    pub const ALL: [A4; 12] = {
        let mut all = [A4(0); 12];
        let mut i = 0;
        while i < 12 {
            all[i] = A4(i as u8);
            i += 1;
        }
        all
    };

    /// The element with index `i < 12`.
    pub const fn new(i: u8) -> Option<A4> {
        if i < 12 { Some(A4(i)) } else { None }
    }

    /// The element `k ∘ c` from its K4 part (`< 4`) and C3 part (`< 3`).
    pub const fn from_parts(k4: u8, c3: u8) -> A4 {
        assert!(k4 < 4 && c3 < 3);
        A4(c3 * 4 + k4)
    }

    /// The element with the given even axis permutation.
    pub const fn from_perm(perm: [u8; 4]) -> Option<A4> {
        match index_of(perm) {
            Some(i) => Some(A4(i)),
            None => None,
        }
    }

    pub const fn index(self) -> u8 {
        self.0
    }

    pub const fn perm(self) -> [u8; 4] {
        PERMS[self.0 as usize]
    }

    /// The K4 part, in `0..4`.
    pub const fn k4(self) -> u8 {
        self.0 & 3
    }

    /// The image in the quotient A4/K4 ≅ C3, in `0..3`.
    pub const fn c3(self) -> u8 {
        self.0 >> 2
    }

    /// `self ∘ rhs`.
    pub const fn mul(self, rhs: A4) -> A4 {
        A4(MUL[self.0 as usize][rhs.0 as usize])
    }

    pub const fn inverse(self) -> A4 {
        A4(INV[self.0 as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_axioms() {
        for a in A4::ALL {
            assert_eq!(a.mul(A4::IDENTITY), a);
            assert_eq!(a.mul(a.inverse()), A4::IDENTITY);
            for b in A4::ALL {
                for c in A4::ALL {
                    assert_eq!(a.mul(b).mul(c), a.mul(b.mul(c)));
                }
            }
        }
    }

    #[test]
    fn c3_is_a_homomorphism() {
        for a in A4::ALL {
            for b in A4::ALL {
                assert_eq!(a.mul(b).c3(), (a.c3() + b.c3()) % 3);
            }
        }
    }

    #[test]
    fn semidirect_decomposition() {
        for a in A4::ALL {
            for b in A4::ALL {
                let k = a.k4() ^ K4_ROT[(a.c3() * 4 + b.k4()) as usize];
                let c = C3_ADD[(a.c3() * 4 + b.c3()) as usize];
                assert_eq!(a.mul(b), A4::from_parts(k, c));
            }
        }
    }

    #[test]
    fn k4_is_normal() {
        for g in A4::ALL {
            for k in 0..4 {
                let conj = g.mul(A4::from_parts(k, 0)).mul(g.inverse());
                assert_eq!(conj.c3(), 0);
            }
        }
    }
}
