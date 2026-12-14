// The entries of `by_hash::OWN_BARRIERS`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // CS_CollectTriangles_Meshlets (1024 x 1 x 1: sixteen console waves; 32 KiB of LDS
    // allocated). Per group: dword 0 the highest visible triangle index, 1 the compaction
    (0x6b82_bc7d_2201_6cb5, 8187),
    // CS_CollectTriangles (1024 x 1 x 1; 32 KiB of LDS allocated): the program above in another
    // build, with the same LDS layout, the same phases and the same count of every LDS, barrier
    (0x6832_a9da_15c2_e584, 8187),
    // CS_BuildProjDecalTrailVertexBufferFromNodes (512 x 1 x 1: eight console waves; 5248 dwords
    // of LDS allocated). Dwords 0..1023 sort keys, 1024 the base of the group's output, 1025 the
    (0x1d43_4307_d981_352a, 5123),
    // CS_BuildProjDecalTrailProjectionBoxInstances (512 x 1 x 1; 5248 dwords of LDS allocated):
    // the program above, its code through 0x700 the same up to registers and LDS offsets. Dword
    (0x3b02_415f_67c6_b0d8, 5123),
]
