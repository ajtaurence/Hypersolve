//! Symmetry: conjugation against the oracle, solution mapping, and orbit counts.

mod common;

use hypersolve_core::oracle::Oracle;
use hypersolve_core::symmetry::{self, N_SYMMETRIES};
use hypersolve_core::{Cube, Move, SignedPerm, Symmetry, Twist};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

fn rng() -> StdRng {
    StdRng::seed_from_u64(384)
}

fn random_moves(rng: &mut StdRng, n: usize) -> Vec<Move> {
    (0..n)
        .map(|_| Move::new(rng.random_range(0..92)).unwrap())
        .collect()
}

/// Conjugation computed on the reference model.
fn oracle_conjugate(c: &Cube, s: SignedPerm) -> (Cube, SignedPerm) {
    let x = Oracle::from_cube(c);
    let mut y = Oracle::SOLVED;
    for h in 0..16u8 {
        let h2 = Symmetry::from_perm(s);
        let _ = h2;
        let image = hypersolve_core::geometry::position_index(
            s.apply(hypersolve_core::geometry::position_vector(h)),
        );
        y.pieces[image as usize] = s.compose(x.pieces[h as usize]).compose(s.inverse());
    }
    let frame = y.normalize();
    (y.to_cube(), frame.inverse().compose(s))
}

#[test]
fn symmetry_counts() {
    assert_eq!(Symmetry::all().len(), N_SYMMETRIES);
    assert_eq!(Symmetry::automorphisms().count(), 24);
    assert_eq!(
        Symmetry::automorphisms()
            .filter(|s| s.is_rotation())
            .count(),
        12
    );
}

#[test]
fn conjugation_matches_oracle() {
    let mut rng = rng();
    let states: Vec<Cube> = (0..20).map(|_| Cube::random(&mut rng)).collect();
    for s in Symmetry::all() {
        for c in &states {
            let (fast, frame) = c.conjugate(s);
            fast.validate().unwrap();
            assert_eq!((fast, frame), oracle_conjugate(c, s.perm()), "{s:?}");
        }
    }
}

#[test]
fn identity_and_composition() {
    let mut rng = rng();
    let id = Symmetry::from_perm(SignedPerm::IDENTITY);
    for _ in 0..50 {
        let c = Cube::random(&mut rng);
        assert_eq!(c.conjugate(id), (c, SignedPerm::IDENTITY));
        let s1 = Symmetry::new(rng.random_range(0..384)).unwrap();
        let s2 = Symmetry::new(rng.random_range(0..384)).unwrap();
        // Conjugation is a group action on states up to rotation.
        let y2 = c.conjugate(s1).0.conjugate(s2).0;
        assert_eq!(c.conjugate(s2.compose(s1)).0, y2);
    }
}

#[test]
fn automorphisms_map_moves() {
    let mut rng = rng();
    for s in Symmetry::automorphisms() {
        for _ in 0..20 {
            let c = Cube::random(&mut rng);
            let m = Move::new(rng.random_range(0..92)).unwrap();
            let m2 = s.conjugate_move(m).unwrap();
            assert_eq!(c.apply(m).conjugate(s).0, c.conjugate(s).0.apply(m2));
        }
    }
    assert!(
        Symmetry::all()
            .filter(|s| !s.is_automorphism())
            .all(|s| s.conjugate_move(Move::new(0).unwrap()).is_none())
    );
}

#[test]
fn solutions_map_through_symmetries() {
    let mut rng = rng();
    for _ in 0..200 {
        let scramble = random_moves(&mut rng, 20);
        let x = Cube::SOLVED.apply_all(scramble.iter().copied());
        let solution: Vec<Twist> = symmetry::invert_sequence(&scramble)
            .iter()
            .map(|m| m.twist())
            .collect();
        assert!(x.twist_all(solution.iter().copied()).is_solved());

        let s = Symmetry::new(rng.random_range(0..384)).unwrap();
        let (y, frame) = x.conjugate(s);
        let mapped = symmetry::map_twists(&solution, frame);
        assert!(y.twist_all(mapped.iter().copied()).is_solved());
        assert_eq!(symmetry::unmap_twists(&mapped, frame), solution);

        // Inversion: the scramble itself solves the inverse.
        assert!(x.inverse().apply_all(scramble.iter().copied()).is_solved());
    }
}

#[test]
fn canonical_is_a_class_invariant() {
    let mut rng = rng();
    for _ in 0..20 {
        let c = Cube::random(&mut rng);
        let k = c.canonical();
        for img in c.symmetric_images().step_by(37) {
            assert_eq!(img.canonical(), k);
        }
        assert_eq!(c.inverse().canonical(), k);
        assert_eq!(768 % c.orbit_size(), 0);
    }
    assert_eq!(Cube::SOLVED.orbit_size(), 1);
}

/// Number of symmetry classes in each sphere. Also checks every symmetric image of a
/// state lies in the same sphere, i.e. symmetries preserve distance.
fn orbit_counts(max_depth: usize, with_inversion: bool) -> Vec<usize> {
    let layers = common::sphere_layers(max_depth);
    layers
        .iter()
        .map(|layer| {
            let mut visited = vec![false; layer.len()];
            let mut orbits = 0;
            for i in 0..layer.len() {
                if visited[i] {
                    continue;
                }
                orbits += 1;
                let c = Cube::from_bytes(layer[i].to_le_bytes()).unwrap();
                let images: Vec<Cube> = if with_inversion {
                    c.symmetric_images().collect()
                } else {
                    Symmetry::all().map(|s| c.conjugate(s).0).collect()
                };
                for img in images {
                    let j = layer
                        .binary_search(&img.to_u128())
                        .expect("symmetric image at a different distance");
                    visited[j] = true;
                }
            }
            orbits
        })
        .collect()
}

/// Class counts under the 384 frames (no inversion), from the God's-number research.
#[test]
fn orbit_counts_to_depth_3() {
    assert_eq!(orbit_counts(3, false), [1, 4, 61, 1_571]);
    assert_eq!(orbit_counts(3, true), [1, 4, 39, 850]);
}

#[test]
#[ignore = "takes ~1 GB; run with --release -- --ignored"]
fn orbit_count_depth_4() {
    assert_eq!(orbit_counts(4, false)[4], 67_883);
    assert_eq!(orbit_counts(4, true), [1, 4, 39, 850, 34_255]);
}

/// The 768 images of a state form a closed class: every image has the same set of
/// images. (Inversion does not commute with renormalized frames, so this is not
/// automatic.)
#[test]
fn classes_are_closed() {
    let mut rng = rng();
    let image_set = |c: &Cube| {
        let mut v: Vec<u128> = c.symmetric_images().map(|x| x.to_u128()).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    for _ in 0..10 {
        let c = Cube::SOLVED.apply_all(random_moves(&mut rng, 3));
        let set = image_set(&c);
        for img in c.symmetric_images() {
            assert_eq!(image_set(&img), set);
        }
    }
}

/// The fast representative is the same for every member of a class, and is itself a
/// member: random states, short scrambles (often symmetric) and solved-adjacent states.
#[test]
fn representative_is_a_class_invariant() {
    let mut rng = rng();
    let mut states: Vec<Cube> = (0..20).map(|_| Cube::random(&mut rng)).collect();
    for n in 0..6 {
        for _ in 0..20 {
            states.push(Cube::SOLVED.apply_all(random_moves(&mut rng, n)));
        }
    }
    for c in states {
        let r = c.representative();
        r.validate().unwrap();
        assert_eq!(
            r.canonical(),
            c.canonical(),
            "the representative is in the class"
        );
        for img in c.symmetric_images() {
            assert_eq!(img.representative(), r, "{c:?}");
        }
    }
}

/// Class counts by representative match the brute-force counts.
#[test]
fn representative_counts_classes() {
    let layers = common::sphere_layers(3);
    let counts: Vec<usize> = layers
        .iter()
        .map(|layer| {
            let mut reps: Vec<u128> = layer
                .iter()
                .map(|&s| {
                    Cube::from_bytes(s.to_le_bytes())
                        .unwrap()
                        .representative()
                        .to_u128()
                })
                .collect();
            reps.sort_unstable();
            reps.dedup();
            reps.len()
        })
        .collect();
    assert_eq!(counts, [1, 4, 39, 850]);
}

/// The SIMD representative (when the CPU has it) equals the scalar one.
#[test]
fn representative_paths_agree() {
    let mut rng = rng();
    for n in 0..12 {
        for _ in 0..200 {
            let c = Cube::SOLVED.apply_all(random_moves(&mut rng, n));
            assert_eq!(c.representative(), c.representative_scalar());
        }
    }
    for _ in 0..2000 {
        let c = Cube::random(&mut rng);
        assert_eq!(c.representative(), c.representative_scalar());
    }
}
