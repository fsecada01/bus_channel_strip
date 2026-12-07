// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Francis Secada
//! Raster UI assets embedded in the plugin binary (Phase 5, Blender asset pipeline).
//!
//! Each image is `include_bytes!`'d so the plugin stays a single self-contained file, then
//! registered with vizia under a string key. CSS refers to the key: `url("brand_plate")`.
//! Registration uses [`ImageRetentionPolicy::Forever`]: vizia otherwise drops an image that no
//! view used for a frame, and the hover/active plate variants are unused most of the time.
//!
//! The plate PNGs are rendered by `scripts/render_brand_plate.py` (Blender 5.x, Cycles CPU,
//! fixed seed): `blender -b -P scripts/render_brand_plate.py -- --out assets/ui`. Any other
//! source works too as long as the file names and pixel size stay the same; no code changes
//! are needed. `scripts/gen_brand_plate_placeholder.py` is the Blender-free fallback.
//!
//! Adding an asset: put the PNG in `assets/ui/`, add a [`UiImage`] row to [`IMAGES`], reference
//! the key from `styles.rs`. The tests below fail if a row has no valid PNG or no CSS user.

use vizia_plug::vizia::prelude::*;

/// One embedded image and the key CSS uses to refer to it.
pub struct UiImage {
    pub key: &'static str,
    pub bytes: &'static [u8],
}

pub const IMAGES: &[UiImage] = &[
    UiImage {
        key: "brand_plate",
        bytes: include_bytes!("../assets/ui/brand_plate.png"),
    },
    UiImage {
        key: "brand_plate_hover",
        bytes: include_bytes!("../assets/ui/brand_plate_hover.png"),
    },
    UiImage {
        key: "brand_plate_active",
        bytes: include_bytes!("../assets/ui/brand_plate_active.png"),
    },
    UiImage {
        key: "knob_api_gain",
        bytes: include_bytes!("../assets/ui/knob_api_gain.png"),
    },
    UiImage {
        key: "knob_api_freq",
        bytes: include_bytes!("../assets/ui/knob_api_freq.png"),
    },
    UiImage {
        key: "knob_api_q",
        bytes: include_bytes!("../assets/ui/knob_api_q.png"),
    },
    UiImage {
        key: "knob_pointer",
        bytes: include_bytes!("../assets/ui/knob_pointer.png"),
    },
    UiImage {
        key: "api550_faceplate",
        bytes: include_bytes!("../assets/ui/api550_faceplate.png"),
    },
    UiImage {
        key: "name_badge",
        bytes: include_bytes!("../assets/ui/name_badge.png"),
    },
    UiImage {
        key: "name_badge_hover",
        bytes: include_bytes!("../assets/ui/name_badge_hover.png"),
    },
    UiImage {
        key: "buttercomp2_faceplate",
        bytes: include_bytes!("../assets/ui/buttercomp2_faceplate.png"),
    },
    UiImage {
        key: "pultec_faceplate",
        bytes: include_bytes!("../assets/ui/pultec_faceplate.png"),
    },
    UiImage {
        key: "transformer_faceplate",
        bytes: include_bytes!("../assets/ui/transformer_faceplate.png"),
    },
    UiImage {
        key: "punch_faceplate",
        bytes: include_bytes!("../assets/ui/punch_faceplate.png"),
    },
    UiImage {
        key: "haas_faceplate",
        bytes: include_bytes!("../assets/ui/haas_faceplate.png"),
    },
    UiImage {
        key: "knob_brass",
        bytes: include_bytes!("../assets/ui/knob_brass.png"),
    },
    UiImage {
        key: "knob_oxide",
        bytes: include_bytes!("../assets/ui/knob_oxide.png"),
    },
    UiImage {
        key: "knob_crimson",
        bytes: include_bytes!("../assets/ui/knob_crimson.png"),
    },
    UiImage {
        key: "knob_indigo",
        bytes: include_bytes!("../assets/ui/knob_indigo.png"),
    },
    UiImage {
        key: "fet_faceplate",
        bytes: include_bytes!("../assets/ui/fet_faceplate.png"),
    },
    UiImage {
        key: "ratio_btn_off",
        bytes: include_bytes!("../assets/ui/ratio_btn_off.png"),
    },
    UiImage {
        key: "ratio_btn_on",
        bytes: include_bytes!("../assets/ui/ratio_btn_on.png"),
    },
    UiImage {
        key: "knob_bakelite",
        bytes: include_bytes!("../assets/ui/knob_bakelite.png"),
    },
    UiImage {
        key: "optical_faceplate",
        bytes: include_bytes!("../assets/ui/optical_faceplate.png"),
    },
    UiImage {
        key: "vca_faceplate",
        bytes: include_bytes!("../assets/ui/vca_faceplate.png"),
    },
    UiImage {
        key: "knob_teal",
        bytes: include_bytes!("../assets/ui/knob_teal.png"),
    },
    UiImage {
        key: "dyneq_faceplate",
        bytes: include_bytes!("../assets/ui/dyneq_faceplate.png"),
    },
    UiImage {
        key: "dyneq_backplate",
        bytes: include_bytes!("../assets/ui/dyneq_backplate.png"),
    },
    UiImage {
        key: "sheen_backplate",
        bytes: include_bytes!("../assets/ui/sheen_backplate.png"),
    },
    UiImage {
        key: "knob_chicken",
        bytes: include_bytes!("../assets/ui/knob_chicken.png"),
    },
    UiImage {
        key: "knob_ptr_chicken",
        bytes: include_bytes!("../assets/ui/knob_ptr_chicken.png"),
    },
    UiImage {
        key: "knob_fluted",
        bytes: include_bytes!("../assets/ui/knob_fluted.png"),
    },
    UiImage {
        key: "knob_davies",
        bytes: include_bytes!("../assets/ui/knob_davies.png"),
    },
    UiImage {
        key: "knob_ptr_davies",
        bytes: include_bytes!("../assets/ui/knob_ptr_davies.png"),
    },
    UiImage {
        key: "knob_dual",
        bytes: include_bytes!("../assets/ui/knob_dual.png"),
    },
    UiImage {
        key: "knob_ptr_dual",
        bytes: include_bytes!("../assets/ui/knob_ptr_dual.png"),
    },
    UiImage {
        key: "knob_hex",
        bytes: include_bytes!("../assets/ui/knob_hex.png"),
    },
    UiImage {
        key: "fader_track_tall",
        bytes: include_bytes!("../assets/ui/fader_track_tall.png"),
    },
    UiImage {
        key: "fader_track_short",
        bytes: include_bytes!("../assets/ui/fader_track_short.png"),
    },
    UiImage {
        key: "fader_track_wide",
        bytes: include_bytes!("../assets/ui/fader_track_wide.png"),
    },
    UiImage {
        key: "fader_track_wshort",
        bytes: include_bytes!("../assets/ui/fader_track_wshort.png"),
    },
    UiImage {
        key: "fader_cap_black",
        bytes: include_bytes!("../assets/ui/fader_cap_black.png"),
    },
    UiImage {
        key: "fader_cap_ivory",
        bytes: include_bytes!("../assets/ui/fader_cap_ivory.png"),
    },
    UiImage {
        key: "fader_cap_red",
        bytes: include_bytes!("../assets/ui/fader_cap_red.png"),
    },
    UiImage {
        key: "fader_hcap_black",
        bytes: include_bytes!("../assets/ui/fader_hcap_black.png"),
    },
    UiImage {
        key: "fader_hcap_ivory",
        bytes: include_bytes!("../assets/ui/fader_hcap_ivory.png"),
    },
    UiImage {
        key: "fader_hcap_red",
        bytes: include_bytes!("../assets/ui/fader_hcap_red.png"),
    },
];

/// Register every embedded image with vizia. Call once while building the editor, before the
/// first frame draws.
pub fn load_all(cx: &mut Context) {
    for image in IMAGES {
        cx.load_image(image.key, image.bytes, ImageRetentionPolicy::Forever);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::styles::COMPONENT_STYLES;

    const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

    /// Width and height from a PNG's IHDR chunk (big-endian u32s at offsets 16 and 20).
    fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
        if bytes.len() < 24 || bytes[..8] != PNG_SIGNATURE || &bytes[12..16] != b"IHDR" {
            return None;
        }
        let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        Some((w, h))
    }

    /// The brass plate (and its hover/active states) is ~230x45 css px at 100% zoom; the art
    /// is 768x150 so it stays sharp up to the 200% zoom step. A wrong-sized swap-in would
    /// show up as a stretched plate, so pin it here.
    const PLATE_SIZE: (u32, u32) = (768, 150);

    /// Knob sprites render at 192x192 so a ~60 css px knob stays sharp at the 200% zoom step.
    const KNOB_SIZE: (u32, u32) = (192, 192);

    /// Push-button sprites (FET ratio row), drawn about 46x29 css px.
    const BUTTON_SIZE: (u32, u32) = (128, 80);

    /// Module name badges, drawn about 254x48 css px.
    const BADGE_SIZE: (u32, u32) = (512, 96);

    /// Every module faceplate is stretched over the whole module card.
    const FACEPLATE_SIZE: (u32, u32) = (512, 1024);

    /// The full-width back views (Dynamic EQ, Sheen) stretch a wide plate over the whole view.
    const BACKPLATE_SIZE: (u32, u32) = (768, 480);

    fn expected_size(key: &str) -> (u32, u32) {
        match key {
            "brand_plate" | "brand_plate_hover" | "brand_plate_active" => PLATE_SIZE,
            "name_badge" | "name_badge_hover" => BADGE_SIZE,
            "fader_track_tall" => (56, 352),
            "fader_track_short" => (56, 208),
            "fader_track_wide" => (352, 56),
            "fader_track_wshort" => (208, 56),
            k if k.starts_with("fader_cap_") => (56, 84),
            k if k.starts_with("fader_hcap_") => (84, 56),
            k if k.starts_with("ratio_btn_") => BUTTON_SIZE,
            k if k.starts_with("knob_") => KNOB_SIZE,
            k if k.ends_with("_faceplate") => FACEPLATE_SIZE,
            k if k.ends_with("_backplate") => BACKPLATE_SIZE,
            other => panic!("add an expected pixel size for `{other}` to this test"),
        }
    }

    #[test]
    fn every_embedded_image_is_a_png_of_the_expected_size() {
        for image in IMAGES {
            assert_eq!(
                png_size(image.bytes),
                Some(expected_size(image.key)),
                "`{}` is not a PNG of the expected size",
                image.key
            );
        }
    }

    #[test]
    fn image_keys_are_unique() {
        for (i, a) in IMAGES.iter().enumerate() {
            for b in &IMAGES[i + 1..] {
                assert_ne!(a.key, b.key, "duplicate image key");
            }
        }
    }

    #[test]
    fn every_image_is_used_by_the_stylesheet() {
        for image in IMAGES {
            let reference = format!("url(\"{}\")", image.key);
            assert!(
                COMPONENT_STYLES.contains(&reference),
                "no CSS rule uses `{reference}`; remove the asset or reference it"
            );
        }
    }

    #[test]
    fn stylesheet_only_references_registered_images() {
        // Every `url("...")` in the stylesheet must name a registered key, otherwise vizia
        // silently draws nothing (it has no error path for an unknown image name).
        let mut rest = COMPONENT_STYLES;
        while let Some(start) = rest.find("url(\"") {
            rest = &rest[start + 5..];
            let end = rest.find('"').expect("unterminated url(\"");
            let key = &rest[..end];
            assert!(
                IMAGES.iter().any(|i| i.key == key),
                "CSS references unregistered image `{key}`"
            );
            rest = &rest[end..];
        }
    }

    #[test]
    fn total_embedded_size_stays_within_budget() {
        // Keep the plugin lean: everything here lands in the binary. Raise deliberately.
        const BUDGET_BYTES: usize = 6 * 1024 * 1024;
        let total: usize = IMAGES.iter().map(|i| i.bytes.len()).sum();
        assert!(total <= BUDGET_BYTES, "embedded images are {total} bytes");
    }
}
