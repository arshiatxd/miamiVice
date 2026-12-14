// The entries of `by_hash::TABLE`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // CS_AlphTransmissionPrefilterMip: a mip chain reduced within the wave. Each lane's quad
    // result goes up through `ds_swizzle` with xor 4, 8 and 16 (0x6d4-0x748, 0x884-0x8a8) under
    (
        0xcdbe_f7a4_c5a6_bfb2,
        "2da4beb386509b77 CS_AlphTransmissionPrefilterMip",
        Rules {
            swizzle_exec: true,
            unread: &[],
        },
    ),
    // CS_RaytracingResolve_ae7b7f3c_Wrapped and CS_RaytracingResolve_b1139868_Wrapped: the layers
    // of a surface's material, each as the console compiler laid out
    (
        0x1009_d116_6a92_7375,
        "0ae69044bfd15035 CS_RaytracingResolve_ae7b7f3c_Wrapped",
        Rules {
            swizzle_exec: false,
            unread: &[
                // to 0x5754
                Unread {
                    join: 0x4318,
                    from: 0x4314,
                    regs: &[Reg::S(1), Reg::S(7)],
                },
            ],
        },
    ),
    // (the same layer code 8 bytes on)
    (
        0x49d4_2693_dffe_5a15,
        "be85f65a58656cec CS_RaytracingResolve_ae7b7f3c_Wrapped",
        Rules {
            swizzle_exec: false,
            unread: &[
                // to 0x575c
                Unread {
                    join: 0x4320,
                    from: 0x431c,
                    regs: &[Reg::S(1), Reg::S(7)],
                },
            ],
        },
    ),
    // (the same layers at other offsets: the first test with the record's first dword, the
    // second as above)
    (
        0xc025_2be5_3697_3bb0,
        "4e69dc8770bf27fc CS_RaytracingResolve_ae7b7f3c_Wrapped",
        Rules {
            swizzle_exec: false,
            unread: &[
                // to 0x4ad4
                Unread {
                    join: 0x4020,
                    from: 0x3fb0,
                    regs: &[Reg::S(1)],
                },
                // to 0x4bf0
                Unread {
                    join: 0x4b98,
                    from: 0x4b18,
                    regs: &[Reg::S(1), Reg::S(6)],
                },
            ],
        },
    ),
    (
        0x3e83_7834_7ebf_d6ef,
        "a73284b60aa303ed CS_RaytracingResolve_ae7b7f3c_Wrapped",
        Rules {
            swizzle_exec: false,
            unread: &[
                // to 0x4c4c
                Unread {
                    join: 0x4198,
                    from: 0x4128,
                    regs: &[Reg::S(1)],
                },
                // to 0x4d68
                Unread {
                    join: 0x4d10,
                    from: 0x4c90,
                    regs: &[Reg::S(1), Reg::S(6)],
                },
            ],
        },
    ),
    (
        0x2888_ef21_2561_3a27,
        "f018c205b5199d39 CS_RaytracingResolve_ae7b7f3c_Wrapped",
        Rules {
            swizzle_exec: false,
            unread: &[
                // to 0x4c1c
                Unread {
                    join: 0x4168,
                    from: 0x40f8,
                    regs: &[Reg::S(1)],
                },
                // to 0x4d30
                Unread {
                    join: 0x4cd8,
                    from: 0x4c60,
                    regs: &[Reg::S(1)],
                },
            ],
        },
    ),
    (
        0xf2e4_d715_aed9_aaa5,
        "203f78efece5bbdf CS_RaytracingResolve_b1139868_Wrapped",
        Rules {
            swizzle_exec: false,
            unread: &[
                // to 0x4694
                Unread {
                    join: 0x3be0,
                    from: 0x3b70,
                    regs: &[Reg::S(1)],
                },
                // to 0x47b0
                Unread {
                    join: 0x4758,
                    from: 0x4754,
                    regs: &[Reg::S(1)],
                },
            ],
        },
    ),
    (
        0x3c89_2f75_2a0e_c7b1,
        "52ab310c43b9f99c CS_RaytracingResolve_b1139868_Wrapped",
        Rules {
            swizzle_exec: false,
            unread: &[
                // to 0x47d4
                Unread {
                    join: 0x3d20,
                    from: 0x3cb0,
                    regs: &[Reg::S(1)],
                },
                // to 0x48e8
                Unread {
                    join: 0x4890,
                    from: 0x4818,
                    regs: &[Reg::S(1), Reg::S(9)],
                },
            ],
        },
    ),
    (
        0xa9b1_6f07_d49b_0865,
        "a1266cc7391ae0d6 CS_RaytracingResolve_b1139868_Wrapped",
        Rules {
            swizzle_exec: false,
            unread: &[
                // to 0x47e4
                Unread {
                    join: 0x3d30,
                    from: 0x3cc0,
                    regs: &[Reg::S(1)],
                },
                // to 0x4900
                Unread {
                    join: 0x48a8,
                    from: 0x48a4,
                    regs: &[Reg::S(1)],
                },
            ],
        },
    ),
    // (the layer test without the index: `s_andn2_b32 vcc, exec, s47` 0x271c skips the record's
    // loads with the flag v21 at 0; s12 holds a dword of a texture descriptor loaded at 0x25ec or
    // 0x2470 there, or a mask, and the layer reads it at 0x2870)
    (
        0x21f4_14fc_a24d_aada,
        "3d10c5ac254b9a3d CS_RaytracingResolve_b1139868_Wrapped",
        Rules {
            swizzle_exec: false,
            unread: &[
                // to 0x2d14
                Unread {
                    join: 0x2780,
                    from: 0x277c,
                    regs: &[Reg::S(12)],
                },
            ],
        },
    ),
    // CS_PrescalarizeLightLoop: per pixel a bit mask per depth bin, an array of 12 dwords in
    // v3..v14, filled in the loop 0x2c8-0x484 over the bins v28 = v21 .. v19, both clamped to 0 ..
    (
        0x7dbc_0571_bb32_c1b7,
        "11eeb27c2d15980d CS_PrescalarizeLightLoop_68be7063_Wrapped",
        Rules {
            swizzle_exec: false,
            unread: &[Unread {
                join: 0x280,
                from: 0xe4,
                regs: &[Reg::V(15), Reg::V(16), Reg::V(17), Reg::V(18)],
            }],
        },
    ),
]
