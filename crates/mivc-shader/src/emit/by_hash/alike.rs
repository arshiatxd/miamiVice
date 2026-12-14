// The entries of `by_hash::ALIKE`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // CS_IrradianceCache_IntegrateIrradianceSH (64 x 1 x 1, one lane per sample of the probe's
    // 8 x 8 map). Every `v_readfirstlane_b32` reads the probe's own data, the same in every
    0x0a5d_4f90_47b3_dce4,
    // CS_IrradianceCache_Shade and _ShadeSecondary ([`WHOLE`]): reciprocals and records of the
    // probe read through `v_readfirstlane_b32` in the first block (Shade 0x128-0x32c), and the
    0xa53a_7977_fe76_2268,
    0xbe14_e72d_8636_2031,
]
