//! Tests only: the engine formulas for seven of the blobs, written from
//! 3-h2-carryover.md's reading of the engine (sections 1.2, 3.2, 3.3, 8.4),
//! not from the bytecode, with the engine's constants (a port of the study's
//! h2-dxbc/proof/py/formulas.py and overrides.json).

use super::interp::Run;
use super::manifest::Role;

/// Each compared role and the constants buffer 0 is given (`None`: seeded).
pub const COMPARED: [(Role, Option<&[f32]>); 7] = [
    // c0 = (F = 1, 0, 0.125, threshold 0.6: the override range, so the bright
    // branch fires); tap offsets c1 = (0.028, 0.05).
    (Role::BloomThreshold, Some(&[1.0, 0.0, 0.125, 0.6, 0.028125, 0.05, 0.0, 0.0])),
    // Rows (±0.078, ±0.078, 0.25, 0.7): spread 1.25 on an 8-texel source.
    (
        Role::BloomBlur4,
        Some(&[
            0.078125, 0.078125, 0.25, 0.7, -0.078125, 0.078125, 0.25, 0.7, 0.078125, -0.078125, 0.25, 0.7, -0.078125,
            -0.078125, 0.25, 0.7,
        ]),
    ),
    (Role::BloomComposite, Some(&[0.375, 0.375, 0.375, 1.0, 1.0, 0.0, 0.0, 0.0])),
    // A real menu gamma and brightness.
    (Role::ScreenGamma, Some(&[0.714, 0.1, 0.0, 0.0])),
    (
        Role::FogAtmospheric,
        Some(&[0.30, 0.35, 0.40, 0.5, 0.10, 0.12, 0.20, 0.25, 0.55, 0.60, 0.70, 0.80]),
    ),
    (Role::DecalLitAlphaBlend, None),
    // decal_scalar 0.5: double multiply.
    (Role::DecalMultiply, Some(&[0.5, 0.0, 0.0, 0.0])),
];

fn sat(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

/// `role`'s output at pixel centre (u, v) of `run`, and how many leading
/// channels the reading defines; `None` for a role without a formula.
pub fn formula(role: Role, run: &Run, u: f64, v: f64) -> Option<([f64; 4], usize)> {
    // TEXCOORD0 is location 3, TEXCOORD1/2 are 4/5, COLOR0 is 1.
    let t0 = run.varying(3, u, v);
    Some(match role {
        // 3.2 step 1: four diagonal taps averaged; rgb = sat((avg - threshold)·4)
        // + avg·avg.a·F·c0.y; a = 2·avg.a·c0.z·F.
        Role::BloomThreshold => {
            let (c0, o) = (run.cb_row(0), run.cb_row(1));
            let mut avg = [0f64; 4];
            for dx in [1.0, -1.0] {
                for dy in [1.0, -1.0] {
                    let tap = run.sample(0, t0[0] + dx * o[0], t0[1] + dy * o[1]);
                    for (sum, value) in avg.iter_mut().zip(tap) {
                        *sum += value / 4.0;
                    }
                }
            }
            let (f, threshold) = (c0[0], c0[3]);
            let rgb = |k: usize| sat((avg[k] - threshold) * 4.0) + avg[k] * avg[3] * c0[0] * c0[1];
            ([rgb(0), rgb(1), rgb(2), 2.0 * avg[3] * c0[2] * f], 4)
        }
        // 3.2 step 4: rgb = the mean of four taps; a = 1.4 · their mean alpha.
        Role::BloomBlur4 => {
            let taps: Vec<[f64; 4]> = (0..4)
                .map(|row| {
                    let r = run.cb_row(row);
                    run.sample(0, t0[0] + r[0], t0[1] + r[1])
                })
                .collect();
            let mean = |k: usize| taps.iter().map(|tap| tap[k]).sum::<f64>() / 4.0;
            ([mean(0), mean(1), mean(2), 1.4 * mean(3)], 4)
        }
        // 3.2 step 5: rgb = 2(blur.rgb·b + blur.a·c0.w·c1.x); the reading
        // gives no alpha.
        Role::BloomComposite => {
            let (c0, c1) = (run.cb_row(0), run.cb_row(1));
            let t = run.sample(0, t0[0], t0[1]);
            let rgb = |k: usize| 2.0 * (t[k] * c0[0] + t[3] * c0[3] * c1[0]);
            ([rgb(0), rgb(1), rgb(2), 0.0], 3)
        }
        // 3.3: pow(in.rgb, c0.x) + c0.y; a = in.a.
        Role::ScreenGamma => {
            let c0 = run.cb_row(0);
            let t = run.sample(0, t0[0], t0[1]);
            let rgb = |k: usize| t[k].powf(c0[0]) + c0[1];
            ([rgb(0), rgb(1), rgb(2), t[3]], 4)
        }
        // 1.2 row 0: depth z from the texture's three digits; the fog colour
        // from the second texture at z-projected coordinates; then
        // fog + z³(sky - fog).
        Role::FogAtmospheric => {
            let (c0, c1, c2) = (run.cb_row(0), run.cb_row(1), run.cb_row(2));
            let d = run.sample(0, t0[0], t0[1]);
            let z = d[0] + d[1] / 256.0 + d[2] / 65536.0;
            let (t1, t2) = (run.varying(4, u, v), run.varying(5, u, v));
            let g = run.sample(2, z * t1[0] + t1[1] + t1[2], z * t2[0] + t2[1] + t2[2]);
            let out = |k: usize| {
                let fog = c0[k] * g[2] + c1[k] * g[3];
                fog + z.powi(3) * (c2[k] - fog)
            };
            ([out(0), out(1), out(2), out(3)], 4)
        }
        // 8.4: a = tex.a · COLOR0.a. Lit alpha-blend: rgb = tex·COLOR0·a.
        // Multiply: rgb = tex·a + max(1 - a, 0)·decal_scalar, alpha 0.
        Role::DecalLitAlphaBlend | Role::DecalMultiply => {
            let t = run.sample(0, t0[0], t0[1]);
            let color = run.varying(1, u, v);
            let a = t[3] * color[3];
            if role == Role::DecalLitAlphaBlend {
                ([t[0] * color[0] * a, t[1] * color[1] * a, t[2] * color[2] * a, a], 4)
            } else {
                let scalar = run.cb_row(0)[0];
                let rgb = |k: usize| t[k] * a + (1.0 - a).max(0.0) * scalar;
                ([rgb(0), rgb(1), rgb(2), 0.0], 4)
            }
        }
        _ => return None,
    })
}

/// [`formula`] at every pixel of `run`, row by row, and its channel count.
pub fn render(role: Role, run: &Run) -> (Vec<[f64; 4]>, usize) {
    let mut channels = 4;
    let mut pixels = Vec::new();
    for py in 0..super::interp::H {
        for px in 0..super::interp::W {
            let (u, v) = Run::uv(px, py);
            let (value, n) = formula(role, run, f64::from(u), f64::from(v)).expect("a compared role");
            channels = n;
            pixels.push(value);
        }
    }
    (pixels, channels)
}
