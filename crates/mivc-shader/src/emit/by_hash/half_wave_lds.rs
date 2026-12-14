// The entries of `by_hash::HALF_WAVE_LDS`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // CS_IrradianceCache_IntegrateIrradianceSH: the 64 lanes' SH terms are summed through LDS
    // without a barrier. Every lane writes its terms at 0x1114-0x1144 to four arrays indexed by the
    0x0a5d_4f90_47b3_dce4,
]
