//! The icons that templates bring: a project that still has one hasn't chosen
//! any. The first eight bytes of each file's SHA-256, from the packages the
//! templates are published in (December 2026, with their older versions).

use sha2::{Digest, Sha256};

#[rustfmt::skip]
const ICONS: &[u64] = &[
    // Angular
    0xf910_2be8_0297_c052,
    // Create React App
    0x3d10_f7da_6c60_3178, 0x6000_b0e9_b0b0_5b3f, 0x9ea4_f4da_7050_c0cc,
    0xc386_396e_c70d_b360,
    // Docusaurus
    0x7fe5_5819_f147_92d9, 0xc2ae_4b0e_5603_791e,
    // Electron Vite
    0x4363_016c_cf35_41c8, 0x4dda_94d0_a2a0_7b15, 0xec52_c041_e34c_547b,
    // Expo
    0x224b_7636_b15e_6728, 0x2427_2cda_eff8_2cc5, 0x27b0_60a7_57a2_9038,
    0x5f4c_0a73_2b63_25bf, 0x74c6_4047_eb55_7b13, 0xa4e0_3069_7a75_71b3,
    0xcd84_e02a_5d54_2a3e, 0xfa60_0be9_ad2f_869c,
    // Flutter
    0x0a91_c6c1_bf24_2e54, 0x1559_1f03_f313_13af, 0x19be_1714_81dc_71a0,
    0x416e_fd77_cde9_32d4, 0x41c7_d42f_6e61_f8fe, 0x4209_a49e_44a9_2ec4,
    0x5d7e_5bdf_01b9_3802, 0x5dee_24dc_104a_c76d, 0x6232_e581_5af1_7e25,
    0x6ad2_2962_3498_e5f1, 0x6aee_06cd_cab6_b2ae, 0x7770_1830_09e9_1411,
    0x7c61_c42f_c7b6_57d9, 0x836c_918c_b613_249e, 0xa9b2_1eb6_f427_1385,
    0xae8c_4458_e41f_1e28, 0xb9ad_02cf_6576_a04d, 0xc098_d3fc_85ca_cff9,
    0xc6e6_d3b2_15ae_744a, 0xcab1_0a0d_391e_c5bc, 0xcc69_28b5_adfc_00db,
    0xd2c8_42e2_2a9f_4ec9, 0xe677_d701_ffe4_af7b,
    // Next.js
    0x2b8a_d2d3_3455_a8f7, 0x3fa5_cd75_7b41_8e18, 0x5599_5dfa_d6ec_b494,
    0xb9e0_c239_b57d_fb22, 0xc0fb_ce0c_d5cd_0d3c, 0xc28f_dd2a_4f31_e2dc,
    0xf081_337b_2fee_635b,
    // Svelte
    0x87df_40b8_fbb4_afb4, 0xd7d9_227f_0fe5_bfb4,
    // Tauri
    0x1f36_89f6_374b_0553, 0x67e0_3dbf_fb5a_a796, 0x6919_4785_eef4_3239,
    0xb5d9_3c8e_c365_c08b, 0xd151_f11e_325f_7502, 0xe38c_a88e_1d54_90f3,
    0xe5d2_738b_baa5_543c,
    // Vite
    0x35ef_61ed_53b3_23ae, 0x4817_7e6f_c4de_d13c, 0x4a74_8afd_4439_18bb,
    0x5be2_1acd_42eb_7b89, 0x61bc_9a16_1de5_8248, 0xceea_c384_34be_7a3b,
    // Vue CLI
    0x03d6_d6da_2545_d3b3, 0xdb74_ab0b_7833_8c1f,
];

pub fn is_from_a_template(bytes: &[u8]) -> bool {
    let digest = Sha256::digest(bytes);
    let start = digest.iter().take(8);
    let start = start.fold(0, |sum, byte| sum << 8 | u64::from(*byte));
    ICONS.contains(&start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_templates_icon_is_known_by_its_bytes() {
        // Next.js's `vercel.svg`.
        let icon = br##"<svg fill="none" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1155 1000"><path d="m577.3 0 577.4 1000H0z" fill="#fff"/></svg>"##;
        assert!(is_from_a_template(icon));
        assert!(!is_from_a_template(&icon[1..]));
    }
}
