//! The shield impact Reach and Halo 4 share: a `shield_impact` tag's
//! settings, the constants `c_render_shield::render_object_internal` submits
//! from them each frame, which damage section's impact an object takes, and
//! which parts draw it. See `docs/reach-preview-research/shield.md`.

use crate::app::model_preview::load::TagReader;
use std::sync::Arc;

use blam_tags::{TagFile, TagStruct};

use super::render::{Gen3Batch, Gen3BatchRef};
use crate::app::model_preview::common::fields::{elements, has_flag};
use crate::app::model_preview::common::random::hashed_real;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::gen3::shaders::Gen3Texture;
use crate::app::model_preview::common::image::Sampler;
use crate::app::model_preview::gen3::materials::read_gen3_bitmap;
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};
use crate::app::model_preview::renderer::RenderCore;
use super::pipeline::gen3_set_cull;
use super::shaders::Gen3Pass;
use super::state::Gen3State;
use crate::app::model_preview::common::named_function::NamedFunction;
use crate::app::model_preview::gl::blit::blit_depth;
use crate::app::model_preview::gl::pass_state::PassState;
use crate::core::shader_translate::SamplerKind;
use eframe::glow::{self, HasContext as _};

/// `shield_impact` `flags`.
const PROCEDURAL_UV: &str = "use procedural uv generation";
const RENDER_ALWAYS: &str = "render always";
/// Bit 3 of the flags word: `add_effect_object_to_transparency_list` (the
/// 360's 0x82790A40) submits no third person effect shield when it is set
/// (`(*(_WORD *)params & 8) == 0`).
const NOT_THIRD_PERSON: &str = "dont render third person";
/// `render_object_internal`'s gate (0x82790E30): it sets the pass up and
/// draws only when the brightest channel of the edge glow, plasma centre
/// and plasma edge colours passes this.
const SHOWN_COLOR: f32 = 1e-4;
/// The scale `render_object_internal` (the 360's 0x82790E30) puts on the
/// hit colour of a cached impact: `scale_real_rgb_color(.., flt_852145D0)`,
/// 4.0 in the 360 build (REACH-FX-AUDIT's read).
const HIT_COLOR_SCALE: f32 = 4.0;
/// `s_shield_parameters::postprocess`'s floor under a range it divides by.
const SMALLEST: f32 = 1e-4;

/// The vertex stage's two noise maps, which the source names as the pixel
/// stage's but the game binds the oscillation textures to.
pub(crate) const OSCILLATION: [&str; 2] = [
    "ReachShieldOscillation_texture1",
    "ReachShieldOscillation_texture2",
];
pub(crate) const PLASMA: [&str; 2] = [
    "GlobalTexture_shield_impact_noise_texture1",
    "GlobalTexture_shield_impact_noise_texture2",
];
/// What the preview's depth reads back as world distance with.
pub(crate) const DEPTH_DECODE: &str = "reach_shield_depth_decode";
pub(crate) const WORLD_SCALE: &str = "reach_shield_world_scale";

/// The sampler every gen3 shield pass sets on its noise maps (SH-GAME):
/// wrapped, `_sampler_filter_bilinear` (linear within a level, the nearest
/// level, no blend between levels: D3D11 `MIN_MAG_LINEAR_MIP_POINT`), no
/// LOD clamp, no bias.
/// - Halo 3 / ODST: `c_object_renderer::render_shield_impact_mesh_part`
///   (Ares `render/render_objects.cpp`, MCC 0x1806E43C0) sets samplers 0
///   and 1 to wrap and `_sampler_filter_bilinear`; Ares'
///   `d3d11_sampler_state_cache` maps that to `MIN_MAG_LINEAR_MIP_POINT`
///   with `D3D11_DEFAULT`'s LOD range.
/// - Reach: `c_render_shield::render_object_internal` (X360 0x82790E30,
///   MCC `haloreach.dll` 0x180280334) calls `setup_texture(.., wrap, 2)`
///   on samplers 0, 1 and the oscillation maps' 20, 21; the 360's filter
///   2 sets MIN and MAG linear, MIP point; MCC's filter table
///   (0x180A34370) gives 2 `0x14`, `MIN_MAG_LINEAR_MIP_POINT`, and the
///   sampler cache (0x1802A19C4) leaves the LOD range open.
/// - Halo 4: `render_object_internal` (X360 0x83AE5FD8, MCC
///   `halo4_tag_test` 0x1408EE840) the same on 0, 1, 23, 24; MCC's table
///   (0x141B87880) gives 2 `0x14` too.
pub(crate) const NOISE_SAMPLER: Sampler = Sampler {
    address: [BitmapAddressMode::Wrap; 2],
    filter: BitmapFilterMode::Bilinear,
};

/// A shield noise map as the game makes and samples it (SH-GAME): the
/// bitmap's own texture (`read_gen3_bitmap`: its format's texels and its
/// stored levels, never a generated chain; `c_rasterizer_texture_ref::
/// allocate_2d_texture` creates `mipmap count + 1` levels, Ares MCC
/// 0x1806D7DA0, Reach X360 0x826ACBB0, Halo 4 X360 0x83B00698) under
/// [`NOISE_SAMPLER`]. Both renderers take these levels and this sampler
/// from the [`Gen3Texture`]: the GL preview through `upload_image_linear`,
/// the wgpu one through `gen3_texture` / `bound_texture`. Before, the GL
/// preview built the chain with `glGenerateMipmap` and wgpu with
/// `mip_below`, both sampled trilinear: the plasma's `pow(1 − |n1 − n2|,
/// ≤60)` turned the two chains' rounding into whole steps.
pub(crate) fn noise_texture(reader: &TagReader, bitmap: &str, uniform: &str) -> Option<Gen3Texture> {
    let (image, texels, mips) = read_gen3_bitmap(reader, bitmap, 0, SamplerKind::Texture2D)?;
    Some(Gen3Texture::sampled(uniform, image, texels, mips, Some(NOISE_SAMPLER)))
}

/// A translated depth fade's decode of the game's reversed depth, as each
/// game's translator spells it.
#[derive(Clone, Copy)]
pub(crate) struct DepthDecode<'a> {
    /// The decode's line, replaced whole.
    pub(crate) line: &'a str,
    /// The sampled depth it reads (`.x` of it) and the scene depth it sets.
    pub(crate) sampled: &'a str,
    pub(crate) scene: &'a str,
    /// The declaration the preview's two uniforms go after.
    pub(crate) anchor: &'a str,
}

/// `decode` made to read the preview's window depth back as world distance
/// from the eye, through [`DEPTH_DECODE`] and [`WORLD_SCALE`]. An error,
/// and the pass untouched, when the translation no longer holds the line or
/// its anchor.
pub(crate) fn rewire_depth_decode(pass: &mut Gen3Pass, decode: DepthDecode<'_>) -> Result<(), String> {
    use crate::core::hlsl::parse::{Scalar, Type};
    let DepthDecode {
        line,
        sampled,
        scene,
        anchor,
    } = decode;
    if !pass.pixel.contains(line) {
        return Err("the depth fade's decode is not where it was".to_owned());
    }
    if !pass.pixel.contains(anchor) {
        return Err(format!("the depth fade's `{anchor}` is not where it was"));
    }
    pass.pixel = pass.pixel.replace(
        line,
        &format!(
            "float l_window_ndc = {sampled}.x * 2.0 - 1.0;
float {scene} = ((l_window_ndc - {DEPTH_DECODE}.y) / ({DEPTH_DECODE}.x - l_window_ndc * {DEPTH_DECODE}.z) + {DEPTH_DECODE}.w) / {WORLD_SCALE};"
        ),
    );
    pass.pixel = pass.pixel.replacen(
        anchor,
        &format!("{anchor}\nuniform vec4 {DEPTH_DECODE};\nuniform float {WORLD_SCALE};"),
        1,
    );
    pass.uniforms
        .push((DEPTH_DECODE.to_owned(), Type::Vector(Scalar::Float, 4)));
    pass.uniforms
        .push((WORLD_SCALE.to_owned(), Type::Scalar(Scalar::Float)));
    Ok(())
}

/// A `shield_impact` function: `shield_color_function_struct` and
/// `shield_scalar_function_struct`.
#[derive(Debug, Clone)]
struct ShieldChannel(NamedFunction);

impl std::ops::Deref for ShieldChannel {
    type Target = NamedFunction;

    fn deref(&self) -> &NamedFunction {
        &self.0
    }
}

impl ShieldChannel {
    fn read(root: TagStruct<'_>, name: &str) -> Option<Self> {
        NamedFunction::read(root, name).map(Self)
    }

    /// `eval_string_id`: what `render_object_internal` knows by name, then
    /// the object's own functions.
    fn lookup(name: &str, state: &ShieldState<'_>) -> Option<f32> {
        Some(match name {
            "" => return None,
            "recent_shield_damage" => state.recent,
            "current_shield_damage" => state.current,
            "shield_intensity" => state.intensity,
            "render_time" => state.time,
            "event_time" => state.event_time,
            "shield_vitality" if state.vitality.is_some() => state.vitality?,
            other => state
                .values
                .and_then(|values| values.get(other))
                .copied()
                .unwrap_or(0.0),
        })
    }

    /// `eval_scalar_function`'s input and range: time, and a fresh random
    /// number on every call, when none is named.
    fn sample(&self, state: &ShieldState<'_>, salt: u32) -> (f32, f32) {
        self.sample_at(state, salt, state.time)
    }

    /// [`Self::sample`] with `input` for an unnamed input:
    /// `eval_scalar_function` (0x827918E0) hands `eval_string_id` its
    /// caller's value, the render time for every function but the hit's,
    /// which takes the impact's age.
    fn sample_at(&self, state: &ShieldState<'_>, salt: u32, input: f32) -> (f32, f32) {
        let input = Self::lookup(&self.input, state).unwrap_or(input);
        let range =
            Self::lookup(&self.range, state).unwrap_or_else(|| hashed_real(state.time, salt));
        (input, range)
    }

    fn scalar(&self, state: &ShieldState<'_>, salt: u32) -> f32 {
        let (input, range) = self.sample(state, salt);
        self.function.evaluate(input, range)
    }

    fn color(&self, state: &ShieldState<'_>, salt: u32) -> [f32; 3] {
        let (input, range) = self.sample(state, salt);
        let color = self.function.evaluate_color(input, range);
        [color.red, color.green, color.blue]
    }
}

/// What `render_object_internal` reads its functions against.
pub(crate) struct ShieldState<'a> {
    /// `state[1]`, the recent impact.
    recent: f32,
    /// `state[2]`, the current impact.
    current: f32,
    /// `state[3]`.
    intensity: f32,
    time: f32,
    values: Option<&'a FunctionValues>,
    /// `shield_vitality`, when the caller answers it rather than the object.
    vitality: Option<f32>,
    /// `state[6]`, `event_time`: 0 for the object's own shield
    /// (`render_object_callback` passes 0), the event's age fraction for an
    /// effect's (`render_effect_object_callback`).
    event_time: f32,
}

impl ShieldState<'_> {
    /// The same, with `shield_vitality` read as `vitality` whatever the
    /// object's functions say.
    pub(crate) fn with_vitality(self, vitality: f32) -> Self {
        Self {
            vitality: Some(vitality),
            ..self
        }
    }
}

/// A `shield_impact` as `s_shield_parameters::postprocess` leaves it.
#[derive(Debug)]
pub(crate) struct ShieldSettings {
    pub(in crate::app::model_preview) procedural: bool,
    render_always: bool,
    /// Not `dont render third person` ([`NOT_THIRD_PERSON`]).
    third_person: bool,
    /// `1 / max(Hit Time, 1e-4)`, as `postprocess` (0x833B17A0) leaves
    /// `+0x164`.
    inverse_hit_time: f32,
    hit_color: Option<ShieldChannel>,
    hit_radius: Option<ShieldChannel>,
    recent_intensity: f32,
    current_intensity: f32,
    scroll_speed: f32,
    oscillation_tiling: f32,
    oscillation_scroll: f32,
    edge_scales: [f32; 4],
    edge_offsets: [f32; 4],
    plasma_scales: [f32; 4],
    depth_fade_params: [f32; 4],
    /// The procedural pass's single fade, in `depth_constants.w`.
    inverse_depth_fade: f32,
    edge_glow: Option<(ShieldChannel, ShieldChannel)>,
    plasma_center: Option<(ShieldChannel, ShieldChannel)>,
    plasma_edge: Option<(ShieldChannel, ShieldChannel)>,
    extrusion: Option<ShieldChannel>,
    oscillation_amplitude: Option<ShieldChannel>,
    pub(crate) textures: Vec<Gen3Texture>,
}

/// The edge radii as `postprocess` turns them into scales and offsets: each
/// `1 - radius`, and the line through outer→0, center→1 and center→1, inner→0.
fn edge_lines(outer: f32, center: f32, inner: f32) -> ([f32; 2], [f32; 2]) {
    let (o, c, i) = (1.0 - outer, 1.0 - center, 1.0 - inner);
    ([1.0 / (c - o), 1.0 / (c - i)], [-o / (c - o), -i / (c - i)])
}

impl ShieldSettings {
    pub(crate) fn read(reader: &TagReader, path: &str) -> Option<Self> {
        let tag = reader.load(path, "shield_impact", *b"shit").ok()?;
        let root = tag.root();
        let real = |name: &str| root.read_real(name).unwrap_or(0.0);
        let flagged = |wanted: &str| has_flag(root, "flags", wanted);
        let ([outer, inner], [outer_offset, inner_offset]) = edge_lines(
            real("Outer Fade Radius"),
            real("Center Radius"),
            real("Inner Fade Radius"),
        );
        let ([plasma_outer, plasma_inner], [plasma_outer_offset, plasma_inner_offset]) = edge_lines(
            real("Plasma Outer Fade Radius"),
            real("Plasma Center Radius"),
            real("Plasma Inner Fade Radius"),
        );
        let tiling = real("Tiling Scale");
        let (edge_sharpness, center_sharpness) = (real("Edge Sharpness"), real("Center Sharpness"));
        let inverse_depth_fade = 1.0 / real("Depth Fade Range").max(SMALLEST);
        let inverse_plasma_fade = 1.0 / real("Plasma Depth Fade Range").max(SMALLEST);
        let pair = |color: &str, intensity: &str| {
            Some((
                ShieldChannel::read(root, color)?,
                ShieldChannel::read(root, intensity)?,
            ))
        };
        let mut textures = Vec::new();
        for (field, uniform) in [
            ("Plasma Noise Texture 0", PLASMA[0]),
            ("Plasma Noise Texture 1", PLASMA[1]),
            ("Oscillation Texture 0", OSCILLATION[0]),
            ("Oscillation Texture 1", OSCILLATION[1]),
        ] {
            let Some(bitmap) = root
                .read_tag_ref_path(field)
                .filter(|bitmap| !bitmap.is_empty())
            else {
                continue;
            };
            if let Some(texture) = noise_texture(reader, &bitmap, uniform) {
                textures.push(texture);
            }
        }
        Some(Self {
            procedural: flagged(PROCEDURAL_UV),
            render_always: flagged(RENDER_ALWAYS),
            third_person: !flagged(NOT_THIRD_PERSON),
            inverse_hit_time: 1.0 / real("Hit Time").max(SMALLEST),
            hit_color: ShieldChannel::read(root, "Hit Color"),
            hit_radius: ShieldChannel::read(root, "Hit Radius"),
            recent_intensity: real("Recent Damage Intensity"),
            current_intensity: real("Current Damage Intensity"),
            scroll_speed: real("Scroll Speed"),
            oscillation_tiling: real("Oscillation Tiling Scale"),
            oscillation_scroll: real("Oscillation Scroll Speed"),
            edge_scales: [outer, inner, plasma_outer, plasma_inner],
            edge_offsets: [
                outer_offset,
                inner_offset,
                plasma_outer_offset,
                plasma_inner_offset,
            ],
            plasma_scales: [
                tiling,
                tiling,
                edge_sharpness - center_sharpness,
                center_sharpness,
            ],
            depth_fade_params: [inverse_depth_fade, inverse_plasma_fade, 0.0, 0.0],
            inverse_depth_fade,
            edge_glow: pair("Edge Glow Color", "Edge Glow Intensity"),
            plasma_center: pair("Plasma Center Color", "Plasma Center Intensity"),
            plasma_edge: pair("Plasma Edge Color", "Plasma Edge Intensity"),
            extrusion: ShieldChannel::read(root, "Extrusion Amount"),
            oscillation_amplitude: ShieldChannel::read(root, "Oscillation Amplitude"),
            textures,
        })
    }

    /// `object_get_active_shield_render_parameters`: shown while the shield
    /// has taken damage, or always if it says so.
    pub(crate) fn showing(&self, damage: f32) -> bool {
        damage > 0.0 || self.render_always
    }

    /// The state `render_object_internal` decompresses, at the moment of an
    /// impact of `damage`: recent and current alike.
    pub(crate) fn state<'a>(
        &self,
        damage: f32,
        time: f32,
        values: Option<&'a FunctionValues>,
    ) -> ShieldState<'a> {
        let intensity = self.recent_intensity * damage + self.current_intensity * damage;
        ShieldState {
            recent: damage,
            current: damage,
            intensity,
            time,
            values,
            vitality: None,
            event_time: 0.0,
        }
    }

    /// The state an effect's shield part draws with
    /// (`render_effect_object_callback`, 0x82790CC8, calling
    /// `render_object_internal` with 1, 1, 1 and the effect object's age):
    /// recent and current damage 1, so the intensity is the sum of both
    /// damage intensities, vitality 1, and `event_time` the event's `age`
    /// fraction (`effects_submit_cheap_attachments`, 0x82EA9570: the event's
    /// age over its duration).
    pub(crate) fn effect_state<'a>(&self, age: f32, time: f32, values: Option<&'a FunctionValues>) -> ShieldState<'a> {
        ShieldState {
            recent: 1.0,
            current: 1.0,
            intensity: self.recent_intensity + self.current_intensity,
            time,
            values,
            vitality: Some(1.0),
            event_time: age,
        }
    }

    /// The hit `render_object_internal` puts at a cached impact (the effect
    /// object's point and age): `impact0_params` the point with the `Hit
    /// Radius` function's value, `impact0_color` the `Hit Color` function's
    /// colour (no intensity) times [`HIT_COLOR_SCALE`] with alpha 1, both
    /// read at `pin(age / Hit Time)` (the unnamed input's value).
    pub(crate) fn effect_impact(&self, state: &ShieldState<'_>, age: f32, point: [f32; 3]) -> [(&'static str, [f32; 4]); 2] {
        let at = (age * self.inverse_hit_time).clamp(0.0, 1.0);
        let radius = self.hit_radius.as_ref().map_or(0.0, |channel| {
            let (input, range) = channel.sample_at(state, 9, at);
            channel.function.evaluate(input, range)
        });
        let color = self.hit_color.as_ref().map_or([0.0; 3], |channel| {
            let (input, range) = channel.sample_at(state, 8, at);
            let color = channel.function.evaluate_color(input, range);
            [color.red, color.green, color.blue].map(|channel| channel * HIT_COLOR_SCALE)
        });
        [("impact0_params", [point[0], point[1], point[2], radius]), ("impact0_color", [color[0], color[1], color[2], 1.0])]
    }

    /// Whether an effect may submit this shield third person
    /// ([`NOT_THIRD_PERSON`]).
    pub(crate) fn shows_third_person(&self) -> bool {
        self.third_person
    }

    /// Every constant the pass reads, but the depth decode, by uniform.
    /// `center` is the bounding sphere's, where a shield with no hit puts it.
    pub(crate) fn values(
        &self,
        state: &ShieldState<'_>,
        center: [f32; 3],
    ) -> ShieldValues {
        let tinted = |pair: &Option<(ShieldChannel, ShieldChannel)>, salt: u32| {
            pair.as_ref().map_or([0.0; 3], |(color, intensity)| {
                let scale = intensity.scalar(state, salt + 1);
                color.color(state, salt).map(|channel| channel * scale)
            })
        };
        let scalar = |channel: &Option<ShieldChannel>, salt: u32| {
            channel
                .as_ref()
                .map_or(0.0, |channel| channel.scalar(state, salt))
        };
        let t = state.time;
        let scroll = t * self.scroll_speed;
        let edge_glow = tinted(&self.edge_glow, 0);
        let plasma = tinted(&self.plasma_center, 2);
        let plasma_edge = tinted(&self.plasma_edge, 4);
        let k = t * self.oscillation_scroll;
        [
            (
                "plasma_offsets",
                [scroll / 12.0, scroll / 13.0, -scroll / 11.0, scroll / 17.0],
            ),
            ("edge_glow", [edge_glow[0], edge_glow[1], edge_glow[2], 1.0]),
            ("plasma_color", [plasma[0], plasma[1], plasma[2], 1.0]),
            (
                "plasma_edge_color",
                [
                    plasma_edge[0] - plasma[0],
                    plasma_edge[1] - plasma[1],
                    plasma_edge[2] - plasma[2],
                    1.0,
                ],
            ),
            ("edge_scales", self.edge_scales),
            ("edge_offsets", self.edge_offsets),
            ("plasma_scales", self.plasma_scales),
            ("depth_fade_params", self.depth_fade_params),
            ("depth_constants", [0.0, 0.0, 0.0, self.inverse_depth_fade]),
            (
                "vertex_params",
                [
                    scalar(&self.extrusion, 6),
                    0.0,
                    scalar(&self.oscillation_amplitude, 7),
                    self.oscillation_tiling,
                ],
            ),
            ("vertex_params2", [k, k, -1.07 * k, 1.08 * k]),
            // No hit: the impact sits at the centre, too small to reach anything.
            (
                "impact0_params",
                [center[0], center[1], center[2], SMALLEST],
            ),
            ("impact0_color", [0.0; 4]),
        ]
    }
}

/// The constants [`ShieldSettings::values`] gives a shield pass, by uniform.
pub(crate) type ShieldValues = [(&'static str, [f32; 4]); 13];

/// `render_object_internal`'s draw gate ([`SHOWN_COLOR`]): the brightest
/// channel of the edge glow, the plasma centre and the plasma edge colour
/// (`plasma_edge_color` holds the edge less the centre, so the edge is the
/// two summed back).
pub(crate) fn shield_glows(values: &ShieldValues) -> bool {
    let get = |name: &str| values.iter().find(|(known, _)| *known == name).map_or([0.0; 4], |(_, value)| *value);
    let (edge, plasma, edge_less) = (get("edge_glow"), get("plasma_color"), get("plasma_edge_color"));
    let brightest = (0..3).map(|c| edge[c].max(plasma[c]).max(edge_less[c] + plasma[c])).fold(f32::MIN, f32::max);
    brightest > SHOWN_COLOR
}

/// `object_get_active_shield_render_parameters`' choice of `shield_impact`,
/// third person: from the last damage section back, the first that is a
/// shield with something to render and is live at rest (not `starts
/// inactive`). A section with an empty `rendering` takes the model's own
/// override, as `model_postprocess_build_damage_new` fills it.
pub(crate) fn shield_impact_path(model: &TagFile) -> Option<String> {
    let root = model.root();
    let info = root.descend("damage info")?;
    if info.read_real("maximum vitality").unwrap_or(0.0) <= 0.0 {
        return None;
    }
    let reference = |holder: TagStruct<'_>, name: &str| {
        holder
            .read_tag_ref_path(name)
            .filter(|path| !path.is_empty())
    };
    let sections = elements(info, "damage sections");
    let chosen = sections.into_iter().rev().find(|section| {
        let starts_inactive = has_flag(*section, "flags", "starts inactive");
        let shield = section
            .read_string_id("shield material name")
            .is_some_and(|name| !name.is_empty());
        let vitality = section.read_real("vitality percentage").unwrap_or(0.0) > 0.0;
        // An empty `rendering` gains an element in postprocess, and so counts.
        let renders = !elements(*section, "rendering").is_empty()
            || reference(root, "shield impact parameter override").is_some();
        shield && vitality && renders && !starts_inactive
    })?;
    match elements(chosen, "rendering").first() {
        Some(rendering) => reference(*rendering, "3rd person impact parameters"),
        None => reference(root, "shield impact parameter override"),
    }
}

/// Whether a part of `material` takes the shield: `render_model_postprocess`
/// leaves flag 0x40 off a part whose material only renders for shields, and
/// off an ordinary part whose material does not refuse them. Decals take it.
pub(crate) fn draws_shield(shield_only: bool, never_shield: bool, decal: bool) -> bool {
    shield_only || (!never_shield && !decal)
}

/// The parts of `frame` that take the shield, with their materials.
pub(in crate::app::model_preview) fn shield_parts(
    core: &RenderCore,
    frame: &ModelGpuFrame,
) -> Vec<Gen3Batch> {
    frame
        .shield_batches
        .iter()
        .filter_map(|&index| Gen3BatchRef::new(&frame.preview, index))
        .filter_map(|batch| {
            let index = batch.material_index as usize;
            let material = core.gen3_material(frame, index)?;
            let textures = frame.textures.as_ref()?.get(index)?;
            draws_shield(textures.shield_only, textures.never_shield, material.decal)
                .then(|| (batch, Arc::clone(material)))
        })
        .collect()
}

/// A shield's draw: the `parts` it covers, the shield's `pass`, and the
/// game's `values` for it.
pub(in crate::app::model_preview) struct ShieldDraw<'a> {
    pub(in crate::app::model_preview) parts: &'a [Gen3Batch],
    pub(in crate::app::model_preview) pass: &'a Arc<Gen3Pass>,
    pub(in crate::app::model_preview) values: ShieldValues,
}

impl Gen3State {
    /// `c_render_shield::render_object_internal` for Reach and Halo 4: each
    /// of `shield.parts` through the shield's pass, with the game's values,
    /// added over what lies behind with no depth written and no face culled.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn draw_shield_parts(
        &mut self,
        core: &mut RenderCore,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
        shield: &ShieldDraw<'_>,
    ) {
        let ShieldDraw { parts, pass, values } = shield;
        let camera = &frame.camera;
        let eye = if camera.perspective > 0.0 {
            1.0 / camera.perspective
        } else {
            1.0e5
        };
        let decode = [
            camera.depth_scale * camera.depth_map[0],
            camera.depth_map[1],
            camera.perspective,
            eye,
        ];
        unsafe {
            // What the pass fades against: everything drawn so far.
            if let Some(targets) = self.targets.as_ref() {
                blit_depth(
                    gl,
                    targets.accumulation_framebuffer,
                    targets.depth_copy_framebuffer,
                    targets.size,
                );
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(targets.accumulation_framebuffer));
                self.depth_copy = Some(targets.depth_copy);
            }
            shield_pass_state(core.slots[slot].vertex_array).apply(gl);
            self.pass_values.set(
                values
                    .iter()
                    .copied()
                    .chain([(DEPTH_DECODE, decode), (WORLD_SCALE, [camera.scale; 4])]),
            );
            for (batch, material) in parts.iter() {
                self.draw_pass(core, crate::app::model_preview::gen3::pipeline::FrameSlot { gl, frame, slot }, batch, material, pass, None);
            }
            self.pass_values.clear();
            gen3_set_cull(gl, frame);
        }
    }
}

/// What the shield impact draws with: the model's vertices, tested against
/// the depth drawn so far without writing it, both faces, added in every
/// channel (`_alpha_blend_additive`, Ares `render_objects.cpp` 1310).
fn shield_pass_state(vertex_array: glow::NativeVertexArray) -> PassState {
    PassState::new()
        .bind_vertex_array(vertex_array)
        .enable(glow::DEPTH_TEST)
        .depth_func(glow::LEQUAL)
        .depth_mask(false)
        .disable(glow::CULL_FACE)
        .enable(glow::BLEND)
        .blend_equation(glow::FUNC_ADD)
        .blend_func(glow::ONE, glow::ONE)
        .color_mask([true, true, true, true])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WP16b-28: the shield pass's state, as raw calls made it, now a named
    /// `PassState`: the same calls, in the same order.
    #[test]
    fn the_shield_pass_adds_over_the_depth_without_writing_it() {
        use crate::app::model_preview::gl::pass_state::StateCall::*;
        let array = glow::NativeVertexArray(std::num::NonZeroU32::new(7).unwrap());
        assert_eq!(
            shield_pass_state(array).calls(),
            [
                BindVertexArray(Some(array)),
                Enable(glow::DEPTH_TEST),
                DepthFunc(glow::LEQUAL),
                DepthMask(false),
                Disable(glow::CULL_FACE),
                Enable(glow::BLEND),
                BlendEquation(glow::FUNC_ADD),
                BlendFunc(glow::ONE, glow::ONE),
                ColorMask([true, true, true, true]),
            ]
        );
    }
    use crate::app::export::geometry::load_referenced_tag_from_source;
    use crate::core::source::TagSource;

    #[test]
    fn edge_radii_become_the_lines_through_their_fades() {
        // spartan_3p's: the outer fade at 0.65 → 0, the center at 0.25 → 1.
        let ([outer, inner], [outer_offset, inner_offset]) = edge_lines(0.65, 0.25, 0.0);
        assert!((outer - 2.5).abs() < 1e-5 && (outer_offset + 0.875).abs() < 1e-5);
        assert!((inner + 4.0).abs() < 1e-5 && (inner_offset - 4.0).abs() < 1e-5);
        let at = |c: f32| (c * outer + outer_offset).min(c * inner + inner_offset);
        assert!((at(0.75) - 1.0).abs() < 1e-5, "full at the center");
        assert!(
            at(0.35).abs() < 1e-5 && at(1.0).abs() < 1e-5,
            "nothing past either fade"
        );
    }

    #[test]
    fn a_part_takes_the_shield_unless_its_material_refuses() {
        assert!(draws_shield(false, false, false));
        assert!(!draws_shield(false, true, false));
        assert!(draws_shield(true, false, false));
        assert!(!draws_shield(false, false, true));
    }

    /// `render_object_internal`'s gate: nothing shows while every colour
    /// is black; any channel past 1e-4 of the edge glow, the plasma centre,
    /// or the plasma edge (centre plus `plasma_edge_color`) shows. The
    /// control: an edge equal to the centre leaves `plasma_edge_color` 0,
    /// and the centre alone still shows.
    #[test]
    fn a_shield_shows_only_past_its_colour_gate() {
        let values = |edge: [f32; 3], plasma: [f32; 3], edge_less: [f32; 3]| -> ShieldValues {
            let four = |c: [f32; 3]| [c[0], c[1], c[2], 1.0];
            let mut out: ShieldValues = [("", [0.0; 4]); 13];
            out[0] = ("edge_glow", four(edge));
            out[1] = ("plasma_color", four(plasma));
            out[2] = ("plasma_edge_color", four(edge_less));
            out
        };
        assert!(!shield_glows(&values([0.0; 3], [0.0; 3], [0.0; 3])), "black");
        assert!(!shield_glows(&values([5e-5, 0.0, 0.0], [0.0; 3], [0.0; 3])), "under the gate");
        assert!(shield_glows(&values([0.0, 0.0, 2e-4], [0.0; 3], [0.0; 3])), "the edge glow");
        assert!(shield_glows(&values([0.0; 3], [0.0; 3], [0.0, 3e-4, 0.0])), "the plasma edge");
        assert!(shield_glows(&values([0.0; 3], [0.5, 0.0, 0.0], [0.0; 3])), "control: the centre alone");
    }

    fn kit() -> Option<TagSource> {
        crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloReach)
    }

    fn model(source: &TagSource, path: &str) -> TagFile {
        load_referenced_tag_from_source(source, path, "model", *b"hlmt").unwrap()
    }

    /// With `BLAM_TEST_HREK`: the Spartan and the Elite take their plain
    /// shields, past the armor lock and engineer sections that start inactive;
    /// a model with no shield section takes none.
    #[test]
    fn the_kits_bipeds_take_their_live_shield() {
        let Some(source) = kit() else {
            return;
        };
        let spartan = model(&source, "objects\\characters\\spartans\\spartans");
        assert_eq!(
            shield_impact_path(&spartan).as_deref(),
            Some("fx\\shield_impacts\\spartan_3p")
        );
        let elite = model(&source, "objects\\characters\\elite\\elite");
        assert_eq!(
            shield_impact_path(&elite).as_deref(),
            Some("fx\\shield_impacts\\elite_3p")
        );
        let grunt = model(&source, "objects\\characters\\grunt\\grunt");
        assert_eq!(shield_impact_path(&grunt), None);
    }

    /// With `BLAM_TEST_HREK` (REACH-SHIELDCAMO): m52's club hologram's
    /// effect shield (`m52_club_holo_shield1`: recent 0.4, current 0.6, hit
    /// time 1) as `render_effect_object_callback` draws it: intensity 1
    /// (both damage intensities at damage 1), vitality 1, `event_time` the
    /// event's age; its hit at the effect's point, read at age / hit time;
    /// it shows third person. Controls: the object's own state reads
    /// `event_time` 0 and intensity 0 at no damage, and `hologram_spawn_1p`
    /// (`dont render third person`) submits none.
    #[test]
    fn an_effect_shield_draws_at_its_events_age() {
        let Some(source) = kit() else {
            return;
        };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let settings = ShieldSettings::read(&reader, "objects\\levels\\solo\\m52\\m52_club_hologram\\fx\\m52_club_holo_shield1").unwrap();
        assert!(settings.shows_third_person());
        assert!((settings.inverse_hit_time - 1.0).abs() < 1e-6);
        let state = settings.effect_state(0.25, 3.0, None);
        assert!((state.intensity - 1.0).abs() < 1e-6, "{}", state.intensity);
        assert_eq!(ShieldChannel::lookup("event_time", &state), Some(0.25));
        assert_eq!(ShieldChannel::lookup("shield_vitality", &state), Some(1.0));
        assert_eq!(ShieldChannel::lookup("current_shield_damage", &state), Some(1.0));
        let own = settings.state(0.0, 3.0, None);
        assert_eq!((ShieldChannel::lookup("event_time", &own), own.intensity), (Some(0.0), 0.0), "control: the object's own");
        let [(params_name, params), (color_name, color)] = settings.effect_impact(&state, 0.25, [1.0, 2.0, 3.0]);
        assert_eq!((params_name, color_name), ("impact0_params", "impact0_color"));
        assert_eq!(params[..3], [1.0, 2.0, 3.0]);
        assert_eq!(color[3], 1.0);
        eprintln!("NOTE m52_club_holo_shield1: hit radius {}, hit colour {:?}; values {:?}", params[3], &color[..3], settings.values(&state, [1.0, 2.0, 3.0]));
        let first_person = ShieldSettings::read(&reader, "fx\\shield_impacts\\hologram_spawn_1p").unwrap();
        assert!(!first_person.shows_third_person(), "control: dont render third person");
    }

    /// With `BLAM_TEST_HREK`: spartan_3p as the 360's postprocess leaves
    /// it, and hidden at rest.
    #[test]
    fn spartan_3p_postprocesses_as_the_game_does() {
        let Some(source) = kit() else {
            return;
        };
        let settings = ShieldSettings::read(
            &crate::app::model_preview::load::TagReader::new(&source),
            "fx\\shield_impacts\\spartan_3p",
        )
        .unwrap();
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
        assert!(
            close(settings.edge_scales, [2.5, -4.0, 4.0, -4.0]),
            "{:?}",
            settings.edge_scales
        );
        assert!(
            close(settings.edge_offsets, [-0.875, 4.0, 0.0, 2.0]),
            "{:?}",
            settings.edge_offsets
        );
        assert!(
            close(settings.plasma_scales, [1.75, 1.75, -55.0, 60.0]),
            "{:?}",
            settings.plasma_scales
        );
        assert!(
            close(settings.depth_fade_params, [2.0, 6.667, 0.0, 0.0]),
            "{:?}",
            settings.depth_fade_params
        );
        assert_eq!(settings.textures.len(), 4);
        assert!(!settings.showing(0.0));
        assert!(settings.showing(0.5));
        let state = settings.state(1.0, 2.0, None);
        assert!(
            (state.intensity - 1.5).abs() < 1e-6,
            "0.5 recent and 1 current"
        );
    }

    /// A vitality the caller answers is read over the object's, which is
    /// otherwise what `shield_vitality` reads.
    #[test]
    fn a_given_vitality_answers_over_the_objects_functions() {
        let mut values = FunctionValues::default();
        values.insert("shield_vitality".to_owned(), 0.25);
        let state = ShieldState {
            recent: 0.0,
            current: 0.0,
            intensity: 0.0,
            time: 0.0,
            values: Some(&values),
            vitality: None,
            event_time: 0.0,
        };
        assert_eq!(ShieldChannel::lookup("shield_vitality", &state), Some(0.25));
        let state = state.with_vitality(1.0);
        assert_eq!(ShieldChannel::lookup("shield_vitality", &state), Some(1.0));
        assert_eq!(ShieldChannel::lookup("other", &state), Some(0.0));
    }

    /// SH-GAME, with the Halo 3, Reach and Halo 4 kits: each shield noise
    /// map carries its bitmap's stored levels (never `None`, which would
    /// have both renderers generate a chain), its format's texels and the
    /// shield pass's sampler (`NOISE_SAMPLER`), as the game makes and
    /// samples it. Reach's `spartan_3p`: the 512² plasma 9 past the top, the
    /// 256² oscillation 8, linear texels. Halo 4's incineration
    /// `ground_3p`: `plasma_energy_03` stops at 3 past its 512² top (`max
    /// mipmap level` 4), the control that the chain is the stored one and
    /// not one to 1×1 (a generated chain would hold 9). Halo 3's global
    /// settings: `cloud_1` / `cloud_2` 8 each, their xRGB curve read sRGB
    /// (the control against Reach's linear).
    #[test]
    fn shield_noise_takes_the_stored_levels_and_the_pass_sampler() {
        use crate::app::model_preview::common::image::ImageTexels;
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let counts = |textures: &[Gen3Texture]| -> Vec<(String, Option<usize>)> {
            textures.iter().map(|texture| (texture.uniform.clone(), texture.mips.as_ref().map(|mips| mips.len()))).collect()
        };
        let named = |name: &str, levels: usize| (name.to_owned(), Some(levels));
        let sampled = |textures: &[Gen3Texture]| textures.iter().all(|texture| texture.sampler == Some(NOISE_SAMPLER));
        if let Some(source) = kit_source(GameId::HaloReach) {
            let reader = TagReader::new(&source);
            let settings = ShieldSettings::read(&reader, "fx\\shield_impacts\\spartan_3p").expect("spartan_3p");
            let read = counts(&settings.textures);
            eprintln!("Reach spartan_3p noise levels: {read:?}");
            assert_eq!(read, [named(PLASMA[0], 9), named(PLASMA[1], 9), named(OSCILLATION[0], 8), named(OSCILLATION[1], 8)]);
            assert!(sampled(&settings.textures));
            assert!(settings.textures.iter().all(|texture| texture.texels == ImageTexels::Linear));
        } else {
            eprintln!("Reach kit not set: skipped");
        }
        if let Some(source) = kit_source(GameId::Halo4) {
            let reader = TagReader::new(&source);
            let path = "objects\\weapons\\support_high\\storm_forerunner_incineration_launcher\\fx\\parts\\ground_3p";
            let settings = ShieldSettings::read(&reader, path).expect("ground_3p");
            let read = counts(&settings.textures);
            eprintln!("Halo 4 ground_3p noise levels: {read:?}");
            assert_eq!(read, [named(PLASMA[0], 9), named(PLASMA[1], 3), named(OSCILLATION[0], 8), named(OSCILLATION[1], 8)]);
            assert!(sampled(&settings.textures));
        } else {
            eprintln!("Halo 4 kit not set: skipped");
        }
        if let Some(source) = kit_source(GameId::Halo3) {
            let reader = TagReader::with_game_shaders(&source, true);
            let settings = crate::app::model_preview::gen3::materials::read_shield_settings(&reader, "globals\\global_shield_impact_settings")
                .expect("the global shield settings");
            let read = counts(&settings.textures);
            eprintln!("Halo 3 global noise levels: {read:?}");
            assert_eq!(read, [named("shield_impact_noise_texture1", 8), named("shield_impact_noise_texture2", 8)]);
            assert!(sampled(&settings.textures));
            assert!(settings.textures.iter().all(|texture| texture.texels == ImageTexels::Srgb));
        } else {
            eprintln!("Halo 3 kit not set: skipped");
        }
    }
}
