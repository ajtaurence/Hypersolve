use super::Kernel;
use crate::cube::Cube;
use crate::moves::{Move, N_MOVES};

/// Portable implementation; the reference for all other kernels.
#[derive(Copy, Clone, Debug, Default)]
pub struct Scalar;

impl Kernel for Scalar {
    const NAME: &'static str = "scalar";

    #[inline]
    fn then(self, a: &Cube, b: &Cube) -> Cube {
        a.then(b)
    }

    #[inline]
    fn expand(self, c: &Cube, out: &mut [Cube; N_MOVES]) {
        for (o, m) in out.iter_mut().zip(Move::cubes()) {
            *o = c.then(m);
        }
    }

    #[inline]
    fn then_many(self, states: &mut [Cube], b: &Cube) {
        for s in states {
            *s = s.then(b);
        }
    }
}
