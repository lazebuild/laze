//! What a run may spend, and what it spent.

/// What a check or a render may spend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most steps (`spec/program.md` Cost). A run that needs more stops with
    /// [`Limit::Cost`](crate::link::Limit::Cost).
    pub steps: u64,
    /// The most bytes of the values that each rule of a check, or a whole render, builds
    /// (`spec/program.md` Cost, `spec/template.md` Cost). A run that needs more stops with
    /// [`Limit::Memory`](crate::link::Limit::Memory). A limit above [`Limits::MAX_BYTES`] counts as
    /// that.
    pub bytes: u64,
    /// The most bytes of output of a render.
    pub output: u32,
    /// The most that the define calls of a render nest, counting the export. It is at most
    /// `templates::MAX_DEPTH`.
    pub depth: u32,
}

impl Limits {
    /// The most that [`Limits::bytes`] may be.
    pub const MAX_BYTES: u64 = 1 << 28;

    /// The limits for `n` bytes of values from an untrusted sender (`spec/rules.md` Cost and
    /// `spec/template.md` Limits):
    ///
    /// - 2^20 + 2^6 x `n` steps, at most `u64::MAX`
    /// - 2^20 + 2^4 x `n` bytes, at most [`Limits::MAX_BYTES`]
    /// - 2^24 bytes of output
    /// - define calls 64 deep
    pub const fn untrusted(n: u64) -> Limits {
        let bytes = n.saturating_mul(1 << 4).saturating_add(1 << 20);
        let steps = n.saturating_mul(1 << 6).saturating_add(1 << 20);
        let bytes = if bytes < Limits::MAX_BYTES { bytes } else { Limits::MAX_BYTES };
        Limits { steps, bytes, output: 1 << 24, depth: 64 }
    }
}

/// How the limits of a check, a render or a call are chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Budget {
    /// [`Limits::untrusted`] of the size of the checked value (`spec/rules.md` Cost), or of the
    /// arguments (`spec/template.md` Values).
    Untrusted,
    /// These limits.
    Fixed(Limits),
}

/// What a run spent of its [`Limits`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spent {
    /// The steps.
    pub steps: u64,
    /// The bytes of the values that a render built, or the most that one rule of a check built.
    pub bytes: u64,
}
