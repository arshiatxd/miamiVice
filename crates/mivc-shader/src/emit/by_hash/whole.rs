// The entries of `by_hash::WHOLE`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // CS_ShadowRenderTiledMiscCB (8 x 16 threads: one 16 x 16-pixel tile of checkerboarded
    // local-light shadows per group, two console waves). Its stripped form (deep
    (0x804b342cb4b9d1e9, Rule::LanePairs),
    // Ten more tiled shadow variants of MiscCB's kind (`CS_ShadowRenderTiledMisc*` and
    // `CS_ShadowRenderTiledCascadesAlpha*`): two or four console waves to a group, no LDS, no
    (0x65de113e23fa4fdd, Rule::LanePairs), // CS_ShadowRenderTiledMisc
    (0x466ec41d3f9d24c0, Rule::LanePairs), // CS_ShadowRenderTiledMiscPPPC
    (0x56f3bf2d9388e5a7, Rule::LanePairs), // CS_ShadowRenderTiledMiscCBPPPC
    (0x31d703207b51549a, Rule::LanePairs), // CS_ShadowRenderTiledMiscAlpha
    (0x240cb516c1af0bc3, Rule::LanePairs), // CS_ShadowRenderTiledMiscHair
    (0x1d44a723bdebbf27, Rule::LanePairs), // CS_ShadowRenderTiledMiscHairAlpha
    (0xb4b0427232707598, Rule::LanePairs), // CS_ShadowRenderTiledMiscHairPPPC
    (0xabd7a22106898c66, Rule::LanePairs), // CS_ShadowRenderTiledMiscHairAlphaPPPC
    (0xab5455fc6abb804f, Rule::LanePairs), // CS_ShadowRenderTiledCascadesAlpha
    (0xd7db57731ada919b, Rule::LanePairs), // CS_ShadowRenderTiledCascadesAlphaPPPC

    // CS_GenerateShadowMasks_HairOnly (8 x 8 threads: one 8 x 8-pixel tile per console wave).
    (0x0a5ecfee6b79e13b, Rule::WaveWide),
    // The tiled shadow programs (`CS_ShadowRenderTiled*_9945271c`). A thread group is one
    // tile of the tile list (8 x 16 or 16 x 16 threads: two or four console waves); the code
    (0xf133e35efed2a48a, Rule::LanePairs), // CS_ShadowRenderTiledCascadesAlphaCBPPPC
    (0x20b78ee12ecdb57d, Rule::LanePairs), // CS_ShadowRenderTiledCascadesCBPPPC
    (0xce79e9eba7ae0348, Rule::LanePairs), // CS_ShadowRenderTiledCascadesPPPC
    (0xfa0bd10a35bfef3c, Rule::LanePairs), // CS_ShadowRenderTiledMiscAlphaPPPC
    // The same family without the PPPC paths: CascadesAlphaCB (922e1d0ee1e19a85) and CascadesCB
    // (be6ce5d849d51127). Like the four above: 8 x 16 threads (two console waves), each lane
    (0x922e1d0ee1e19a85, Rule::LanePairs), // CS_ShadowRenderTiledCascadesAlphaCB
    (0xbe6ce5d849d51127, Rule::LanePairs), // CS_ShadowRenderTiledCascadesCB
    // CS_ProjDecalResolve_Vectorized (64 x 1 x 1: an 8 x 8 pixel tile). 0x398: s80 is the
    // number of lanes inside the target (`s_bcnt1_i32_b64` of EXEC after the bounds test).
    (0xc4183d3cbee28e8e, Rule::ConsoleBranches),
    // CS_ProjDecalResolve_Scalarized (64 x 1 x 1). The whole tile goes by its first lane's
    // records: 0x1a38-0x1a98 read v8, v11 and v9 (a loaded word and two bit fields of the
    (0xe4a9f58e3acfcf7b, Rule::ConsoleBranches),
    // CS_GatherDensityAreaForReadBack (4 x 4 x 4). Each step of the march (0x5e8-0x13e4, left
    // when no lane is still marching: SCC of `s_andn2_b64 s[78:79]`) ORs the two words of
    (0x136986812880cead, Rule::ConsoleBranches),
    // CS_GenerateShaderBinOffsets (64 x 1 x 1). Thread t holds bin 64 g + t and its two
    // counts. 0x88, 0x100: their exclusive prefix sums over the 64 lanes (DPP row sums,
    (0x8dd8d739047fe557, Rule::ConsoleBranches),
    // CS_GatherDiffusion (4 x 4 x 4, one voxel a lane). As the density program: 0xc5c ORs the
    // lanes' word masks over the wave and 0xcf8, once per word (0xce8-0xfb0), their light
    (0xce2378e5e8711aad, Rule::ConsoleBranches),
    // ptfx_CS_lightAtlas_Sprite (64 x 1 x 1). Wave-wide values: the minimum and maximum of the
    // lanes' z-bin bounds (0x36a0, 0x36f8: `WaveActiveMin` / `Max` expanded, into s62 and s10)
    (0x2561_af95_77c4_7289, Rule::WaveWideMade),
    // CS_DeferredFallbacksAlpha_SkyProbe (8 x 8 x 1). Wave-wide values: the OR over the wave of
    // the lanes' probe-mask words (0x1ff0 and 0x2d38: `WaveActiveBitOr` expanded, over the word
    (0xb795_3a05_b189_dfc1, Rule::WaveWideMade),
    // CS_ClusterLightsWorldSpace (4 x 4 x 4). The wave is used as 64 workers: lane n tests
    // light base + n against the bounds of the group's 4 x 4 x 4 block, built from the first
    (0xd3e5_b737_ea7c_c150, Rule::WaveWideMade),
    // CS_IrradianceCache_Shade (64 x 1 x 1: one console wave per group, one lane per texel of
    // a probe's 8 x 8 map). Offsets are this program's.
    (0xa53a_7977_fe76_2268, Rule::WaveWide),
    // CS_IrradianceCache_ShadeSecondary: the same code at other offsets (volume ORs at 0x8c20,
    // 0x99b0, 0xc478, 0xd1a8, 0xffd8, 0x10cd8; light ORs at 0x5a34, 0xa94c, 0xe0f0; loops
    (0xbe14_e72d_8636_2031, Rule::WaveWide),
    // CS_Tiling_Generate_Opaque (64 x 1 x 1: one 8 x 8 half-resolution tile per console wave).
    (0x2cc4_c197_ee29_e291, Rule::ConsoleBranches),
    // TV_Tiled_LocalLights (8 x 8 x 1: one console wave, one 8 x 8-pixel tile). Wave-wide
    // values: the tile's sums over all 64 lanes (0x580-0x700 and 0x4c80-0x4d14: DPP rows of
    (0x6f22_5b64_1c5b_0708, Rule::WaveWide),
    // TV_GenerateTiles (8 x 8 x 1: one lane per water tile). Its wave-wide values are the two
    // reservations of its tile lists alone: 0x6a8-0x700 (tiles with no local light, the count at
    (0x1aa2_47ed_3653_b616, Rule::LocalWaves),
]
