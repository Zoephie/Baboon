//! The 51 unique blobs Halo 2 MCC's kit executables carry, by container
//! checksum, each with its role (research 6 section 1.2).
//!
//! Each role is a slot of one of the engine's pixel shader tables, named
//! after the function that creates it in `halo2_tag_test.exe` (research 6
//! section 1.3): `rasterizer_fog_create_pixel_shaders` (table `0xEBC55C`),
//! `rasterizer_bloom_create_pixel_shaders` (`0xEBC81C`),
//! `rasterizer_screen_effect_create_pixel_shaders` (`0xEBC834`),
//! `rasterizer_decals_create_resources` (`0xEBC4FC`),
//! `rasterizer_lens_flares_create_pixel_shaders` (`0xEBC4CC`),
//! `particle_system_lite_create_pixel_shaders` (weather, `0xE953EC`),
//! `rasterizer_widget_create_pixel_shaders` (`0xEBC7FC`),
//! `rasterizer_default_pixel_shader_create` (`0xEB9B70`),
//! `rasterizer_text_initialize` (`0xEBC280`),
//! `rasterizer_dynavobgeom_create_pixel_shaders` (`0xEBC288`),
//! `rasterizer_loading_initialize` (`0xEB9C34`),
//! `rasterizer_debug_create_pixel_shaders` (`0xEBC1D0`),
//! `rasterizer_motion_sensor_initialize` (`0xEBC92C`) and
//! `rasterizer_vertex_shaders_initialize` (`0xEBC940` / `0xEBC94C`).
//!
//! The manifest holds checksums, role names and the reflected constant
//! names only, no code. A checksum it does not know (a new MCC build that
//! recompiled a blob) is matched by structure where the blob's constants are
//! unique to one role ([`identify`]); otherwise the caller keeps its
//! hand-written stand-in and logs the miss.

use super::Shader;
use super::bytecode::Stage;
use super::container::Checksum;

/// The engine table a role belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Table {
    Fog,
    Bloom,
    ScreenEffect,
    Decals,
    LensFlares,
    Weather,
    Widgets,
    Default,
    Text,
    Dynavobgeom,
    Loading,
    Debug,
    MotionSensor,
    VertexShaders,
}

/// What a blob does: its slot in an engine table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    FogAtmospheric,
    FogPatchyComposite,
    FogPatchyCompositeDensity,
    FogPatchyCompositeLayerDepths,
    FogPatchyCompositeLayerDepthsNoColor,
    FogDensityFromTexaccum,
    FogPatchyLayersUnion,
    FogPatchyLayersSeparate,
    FogSky,
    BloomBlur4,
    BloomBlur16,
    BloomThreshold,
    BloomComposite,
    BloomThresholdVariant,
    DepthOfField,
    ScreenFlash,
    ScreenCopy,
    ScreenFade,
    ScreenGamma,
    ScreenBlack,
    ScreenClear,
    DecalAdd,
    DecalError,
    DecalLitAlphaBlend,
    DecalMax,
    DecalMultiply,
    LensFlare,
    VertexColor,
    LensFlareSunTexture,
    LensFlareSunshine,
    LensFlareTinted,
    WeatherTinted,
    WeatherRainSnow,
    WidgetAdditiveSimple,
    WidgetOpaqueFlatshaded,
    WidgetMultiply,
    WidgetLightVolume,
    DefaultDepth,
    Text,
    DynavobgeomLayers,
    DynavobgeomBlend,
    Loading,
    LoadingIntensity,
    LoadingFade,
    DebugLines,
    MotionSensor0,
    MotionSensor1,
    MotionSensor2,
    MotionSensor3,
    VertexShader0,
    VertexShader1,
}

impl Role {
    /// Every role, in manifest order.
    pub const ALL: [Role; 51] = [
        Role::FogAtmospheric,
        Role::FogPatchyComposite,
        Role::FogPatchyCompositeDensity,
        Role::FogPatchyCompositeLayerDepths,
        Role::FogPatchyCompositeLayerDepthsNoColor,
        Role::FogDensityFromTexaccum,
        Role::FogPatchyLayersUnion,
        Role::FogPatchyLayersSeparate,
        Role::FogSky,
        Role::BloomBlur4,
        Role::BloomBlur16,
        Role::BloomThreshold,
        Role::BloomComposite,
        Role::BloomThresholdVariant,
        Role::DepthOfField,
        Role::ScreenFlash,
        Role::ScreenCopy,
        Role::ScreenFade,
        Role::ScreenGamma,
        Role::ScreenBlack,
        Role::ScreenClear,
        Role::DecalAdd,
        Role::DecalError,
        Role::DecalLitAlphaBlend,
        Role::DecalMax,
        Role::DecalMultiply,
        Role::LensFlare,
        Role::VertexColor,
        Role::LensFlareSunTexture,
        Role::LensFlareSunshine,
        Role::LensFlareTinted,
        Role::WeatherTinted,
        Role::WeatherRainSnow,
        Role::WidgetAdditiveSimple,
        Role::WidgetOpaqueFlatshaded,
        Role::WidgetMultiply,
        Role::WidgetLightVolume,
        Role::DefaultDepth,
        Role::Text,
        Role::DynavobgeomLayers,
        Role::DynavobgeomBlend,
        Role::Loading,
        Role::LoadingIntensity,
        Role::LoadingFade,
        Role::DebugLines,
        Role::MotionSensor0,
        Role::MotionSensor1,
        Role::MotionSensor2,
        Role::MotionSensor3,
        Role::VertexShader0,
        Role::VertexShader1,
    ];

    /// A stable dotted name (`fog.atmospheric`), for logs and diagnostics.
    pub fn name(self) -> &'static str {
        match self {
            Role::FogAtmospheric => "fog.atmospheric",
            Role::FogPatchyComposite => "fog.patchy_composite",
            Role::FogPatchyCompositeDensity => "fog.patchy_composite_density",
            Role::FogPatchyCompositeLayerDepths => "fog.patchy_composite_layer_depths",
            Role::FogPatchyCompositeLayerDepthsNoColor => "fog.patchy_composite_layer_depths_no_color",
            Role::FogDensityFromTexaccum => "fog.density_from_texaccum",
            Role::FogPatchyLayersUnion => "fog.patchy_layers_union",
            Role::FogPatchyLayersSeparate => "fog.patchy_layers_separate",
            Role::FogSky => "fog.sky",
            Role::BloomBlur4 => "bloom.blur_4_tap",
            Role::BloomBlur16 => "bloom.blur_16_tap",
            Role::BloomThreshold => "bloom.threshold",
            Role::BloomComposite => "bloom.composite",
            Role::BloomThresholdVariant => "bloom.threshold_variant",
            Role::DepthOfField => "bloom.depth_of_field",
            Role::ScreenFlash => "screen.flash",
            Role::ScreenCopy => "screen.copy",
            Role::ScreenFade => "screen.fade",
            Role::ScreenGamma => "screen.gamma",
            Role::ScreenBlack => "screen.black",
            Role::ScreenClear => "screen.clear",
            Role::DecalAdd => "decal.add",
            Role::DecalError => "decal.error",
            Role::DecalLitAlphaBlend => "decal.lit_alpha_blend",
            Role::DecalMax => "decal.max",
            Role::DecalMultiply => "decal.multiply",
            Role::LensFlare => "lens_flare.flare",
            Role::VertexColor => "shared.vertex_color",
            Role::LensFlareSunTexture => "lens_flare.sun_texture",
            Role::LensFlareSunshine => "lens_flare.sunshine",
            Role::LensFlareTinted => "lens_flare.tinted",
            Role::WeatherTinted => "weather.tinted",
            Role::WeatherRainSnow => "weather.rain_snow",
            Role::WidgetAdditiveSimple => "widget.additive_simple",
            Role::WidgetOpaqueFlatshaded => "widget.opaque_flatshaded",
            Role::WidgetMultiply => "widget.multiply",
            Role::WidgetLightVolume => "widget.light_volume",
            Role::DefaultDepth => "default.depth",
            Role::Text => "text.text",
            Role::DynavobgeomLayers => "dynavobgeom.layers",
            Role::DynavobgeomBlend => "dynavobgeom.blend",
            Role::Loading => "loading.loading",
            Role::LoadingIntensity => "loading.intensity",
            Role::LoadingFade => "loading.fade",
            Role::DebugLines => "debug.lines",
            Role::MotionSensor0 => "motion_sensor.0",
            Role::MotionSensor1 => "motion_sensor.1",
            Role::MotionSensor2 => "motion_sensor.2",
            Role::MotionSensor3 => "motion_sensor.3",
            Role::VertexShader0 => "vertex.0",
            Role::VertexShader1 => "vertex.1",
        }
    }

    /// The engine table and the slot in it. [`Role::VertexColor`]
    /// (`out = COLOR0`) is shared: lens flares [1], and also text [1],
    /// loading [3], weather [1] and debug [1].
    pub fn table(self) -> (Table, u32) {
        match self {
            Role::FogAtmospheric => (Table::Fog, 0),
            Role::FogPatchyComposite => (Table::Fog, 1),
            Role::FogPatchyCompositeDensity => (Table::Fog, 2),
            Role::FogPatchyCompositeLayerDepths => (Table::Fog, 3),
            Role::FogPatchyCompositeLayerDepthsNoColor => (Table::Fog, 4),
            Role::FogDensityFromTexaccum => (Table::Fog, 5),
            Role::FogPatchyLayersUnion => (Table::Fog, 6),
            Role::FogPatchyLayersSeparate => (Table::Fog, 7),
            Role::FogSky => (Table::Fog, 8),
            Role::BloomBlur4 => (Table::Bloom, 0),
            Role::BloomBlur16 => (Table::Bloom, 1),
            Role::BloomThreshold => (Table::Bloom, 2),
            Role::BloomComposite => (Table::Bloom, 3),
            Role::BloomThresholdVariant => (Table::Bloom, 4),
            Role::DepthOfField => (Table::Bloom, 5),
            Role::ScreenFlash => (Table::ScreenEffect, 0),
            Role::ScreenCopy => (Table::ScreenEffect, 1),
            Role::ScreenFade => (Table::ScreenEffect, 2),
            Role::ScreenGamma => (Table::ScreenEffect, 3),
            Role::ScreenBlack => (Table::ScreenEffect, 4),
            Role::ScreenClear => (Table::ScreenEffect, 5),
            Role::DecalAdd => (Table::Decals, 0),
            Role::DecalError => (Table::Decals, 1),
            Role::DecalLitAlphaBlend => (Table::Decals, 2),
            Role::DecalMax => (Table::Decals, 3),
            Role::DecalMultiply => (Table::Decals, 4),
            Role::LensFlare => (Table::LensFlares, 0),
            Role::VertexColor => (Table::LensFlares, 1),
            Role::LensFlareSunTexture => (Table::LensFlares, 2),
            Role::LensFlareSunshine => (Table::LensFlares, 3),
            Role::LensFlareTinted => (Table::LensFlares, 4),
            Role::WeatherTinted => (Table::Weather, 0),
            Role::WeatherRainSnow => (Table::Weather, 2),
            Role::WidgetAdditiveSimple => (Table::Widgets, 0),
            Role::WidgetOpaqueFlatshaded => (Table::Widgets, 1),
            Role::WidgetMultiply => (Table::Widgets, 2),
            Role::WidgetLightVolume => (Table::Widgets, 3),
            Role::DefaultDepth => (Table::Default, 0),
            Role::Text => (Table::Text, 0),
            Role::DynavobgeomLayers => (Table::Dynavobgeom, 0),
            Role::DynavobgeomBlend => (Table::Dynavobgeom, 1),
            Role::Loading => (Table::Loading, 0),
            Role::LoadingIntensity => (Table::Loading, 1),
            Role::LoadingFade => (Table::Loading, 2),
            Role::DebugLines => (Table::Debug, 0),
            Role::MotionSensor0 => (Table::MotionSensor, 0),
            Role::MotionSensor1 => (Table::MotionSensor, 1),
            Role::MotionSensor2 => (Table::MotionSensor, 2),
            Role::MotionSensor3 => (Table::MotionSensor, 3),
            Role::VertexShader0 => (Table::VertexShaders, 0),
            Role::VertexShader1 => (Table::VertexShaders, 1),
        }
    }

    /// Whether a level preview draws with it (research 6 section 1.2, the
    /// "Need" column: fog that runs, the bloom chain, copy, gamma, decals,
    /// and lens flares, weather and widgets): 26 roles.
    pub fn level_preview_needs(self) -> bool {
        matches!(
            self,
            Role::FogAtmospheric | Role::FogPatchyComposite | Role::FogPatchyCompositeLayerDepths
                | Role::FogPatchyLayersUnion | Role::FogPatchyLayersSeparate | Role::FogSky | Role::BloomBlur4
                | Role::BloomThreshold | Role::BloomComposite | Role::ScreenCopy | Role::ScreenGamma
                | Role::DecalAdd | Role::DecalLitAlphaBlend | Role::DecalMax | Role::DecalMultiply
                | Role::LensFlare | Role::VertexColor | Role::LensFlareSunTexture | Role::LensFlareSunshine
                | Role::LensFlareTinted | Role::WeatherTinted | Role::WeatherRainSnow
                | Role::WidgetAdditiveSimple | Role::WidgetOpaqueFlatshaded | Role::WidgetMultiply
                | Role::WidgetLightVolume
        )
    }
}

/// One known blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub role: Role,
    /// Where the first copy sits in `halo2_tag_test.exe` (image base
    /// `0x400000`); diagnostics only, never used to find it.
    pub address: u32,
    pub checksum: Checksum,
    pub stage: Stage,
    /// The reflected constants, as [`super::reflect::Reflection::constants_signature`]
    /// writes them; empty for a blob without a constant buffer.
    pub constants: &'static str,
}

const fn hex_digit(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => panic!("checksum digit"),
    }
}

const fn hex16(text: &str) -> Checksum {
    let bytes = text.as_bytes();
    assert!(bytes.len() == 32, "checksum length");
    let mut out = [0u8; 16];
    let mut i = 0;
    while i < 16 {
        out[i] = (hex_digit(bytes[2 * i]) << 4) | hex_digit(bytes[2 * i + 1]);
        i += 1;
    }
    out
}

const fn entry(role: Role, address: u32, checksum: &str, stage: Stage, constants: &'static str) -> Entry {
    Entry { role, address, checksum: hex16(checksum), stage, constants }
}

/// The 51 blobs, in the order of research 6's table.
pub const MANIFEST: [Entry; 51] = [
    entry(Role::FogAtmospheric, 0xd780f0, "ea6d2866f7070a858b6718a441c15e48", Stage::Pixel, "fog_atmospheric_color[0]@0,fog_atmospheric_secondary_color[0]@16,fog_sky_color[0]@32"),
    entry(Role::FogPatchyComposite, 0xd787a8, "72418f74f0094b76eca42eaa68198dd6", Stage::Pixel, "patchy_color[0]@16,min_density[0]@32,max_density[0]@48"),
    entry(Role::FogPatchyCompositeDensity, 0xd78de8, "28c060ecf8fb8cdf1b414b609dc49a35", Stage::Pixel, "min_density[0]@32,max_density[0]@48"),
    entry(Role::FogPatchyCompositeLayerDepths, 0xd793d0, "1a07b33363c28d0e53d12679cbfc7ad8", Stage::Pixel, "layer_depths[0]@0,patchy_color[0]@16,min_density[0]@32,max_density[0]@48"),
    entry(Role::FogPatchyCompositeLayerDepthsNoColor, 0xd79ad8, "3a73edec3ea82a357c1eebf2ffe3a19b", Stage::Pixel, "layer_depths[0]@0,patchy_color[0]@16,min_density[0]@32,max_density[0]@48"),
    entry(Role::FogDensityFromTexaccum, 0xd7a1c0, "3c56df6ebfa88b4cf1b3e3def523a455", Stage::Pixel, "patchy_color[0]@0"),
    entry(Role::FogPatchyLayersUnion, 0xd7a610, "d1fcb47dbfcdcc8c6471f74e19b15bc9", Stage::Pixel, "layers[4]@0"),
    entry(Role::FogPatchyLayersSeparate, 0xd7ad08, "ea64d41f8bf9b5e3426312bf48ee0a75", Stage::Pixel, "layers[4]@0"),
    entry(Role::FogSky, 0xd7b310, "fc5bd116723272248f3c145d68ad4288", Stage::Pixel, "fog_sky_color[0]@0"),
    entry(Role::BloomBlur4, 0xd83010, "e5d969032c208df0b8fe9254907d285f", Stage::Pixel, "filter_kernel[4]@0"),
    entry(Role::BloomBlur16, 0xd83558, "2b660079a04fd9966ae17ec33e85f2d8", Stage::Pixel, "filter_kernel[16]@0"),
    entry(Role::BloomThreshold, 0xd83a58, "601b3edf255fcc0e9f78c959f1159225", Stage::Pixel, "constants[0]@0,tex_size[0]@16"),
    entry(Role::BloomComposite, 0xd84128, "38aa603d2dcb553c31dc88cc0a23df18", Stage::Pixel, "brightness[0]@0,bloom_alpha_flag[0]@16"),
    entry(Role::BloomThresholdVariant, 0xd84628, "3cc0834752c5a2f05aaded154c267903", Stage::Pixel, "constants[0]@0,brightness[0]@16,bloom_alpha[0]@32"),
    entry(Role::DepthOfField, 0xd84ba8, "e6e2aeaa8f65b592c29e3b732a379ebe", Stage::Pixel, "focus_struct[0]@0,camera_center_depth[0]@16,camera_center_coord[0]@32,z_far_clip[0]@48"),
    entry(Role::ScreenFlash, 0xd63ff8, "040d1a7ca350480ad107e43c155e1402", Stage::Pixel, "constant_color[0]@0,clight_darken[0]@16,cmin_max_invert[0]@32,ctint[0]@48"),
    entry(Role::ScreenCopy, 0xd644a0, "d125334702bac9674bdd7ed7ac0075ad", Stage::Pixel, ""),
    entry(Role::ScreenFade, 0xd64800, "4d362614de4b7317a5696bb343f90b16", Stage::Pixel, "fade[0]@0"),
    entry(Role::ScreenGamma, 0xd64c40, "5a432d407109de3f80df95e9545e7d86", Stage::Pixel, "gamma_bright[0]@0"),
    entry(Role::ScreenBlack, 0xd650d8, "90110dd2679c2546361abf2e3676047e", Stage::Pixel, ""),
    entry(Role::ScreenClear, 0xd652a0, "6f83107369d1689ff291f9c43d8f67de", Stage::Pixel, ""),
    entry(Role::DecalAdd, 0xd76620, "c07b963fcbb7d1c0f8478d13347cbc6b", Stage::Pixel, ""),
    entry(Role::DecalError, 0xd76a68, "49e5a5ce783ee776d7bb38f3d0608eba", Stage::Pixel, ""),
    entry(Role::DecalLitAlphaBlend, 0xd76c30, "e438ee799fe0f94192252af62fa0410e", Stage::Pixel, ""),
    entry(Role::DecalMax, 0xd76ff0, "49df5cd5c0b212777b006bea8b097c5f", Stage::Pixel, ""),
    entry(Role::DecalMultiply, 0xd77398, "b72c51f6feafd5b066fedd53a45fb911", Stage::Pixel, "decal_scalar[0]@0"),
    entry(Role::LensFlare, 0xcb9f20, "fe25d2c37342827382bc4f69fac47156", Stage::Pixel, "color0[0]@256,tint_factor[0]@272"),
    entry(Role::VertexColor, 0xcba470, "9a3f94f1cd9092b1ac2065af83fa286b", Stage::Pixel, ""),
    entry(Role::LensFlareSunTexture, 0xcba758, "ffedd86c83de6e51278edbc4a7bf7fc7", Stage::Pixel, ""),
    entry(Role::LensFlareSunshine, 0xcbaaf0, "8a7d17b6aed02f1b6defb148435ec06f", Stage::Pixel, ""),
    entry(Role::LensFlareTinted, 0xcbb008, "eceab343966421a7fc49678911df72a6", Stage::Pixel, ""),
    entry(Role::WeatherTinted, 0xcbcbc8, "82b6c8180c8f08eae4e518b30932195c", Stage::Pixel, ""),
    entry(Role::WeatherRainSnow, 0xcbd248, "3a8515aa741e89e0c2284ccc9e0d45f1", Stage::Pixel, "tint_colors[3]@0,dot_factors[3]@48"),
    entry(Role::WidgetAdditiveSimple, 0xd80890, "7ad55747bca694c58ebfef36b7c78944", Stage::Pixel, ""),
    entry(Role::WidgetOpaqueFlatshaded, 0xd80c20, "bd38c9f4fa38e57a79c221b5ea264388", Stage::Pixel, ""),
    entry(Role::WidgetMultiply, 0xd80fc8, "ffe4dd8ddf4bff47b7799077018072f7", Stage::Pixel, "color_multiply[0]@0"),
    entry(Role::WidgetLightVolume, 0xd814e8, "5f89372df549f09c1248ffb122227f0c", Stage::Pixel, ""),
    entry(Role::DefaultDepth, 0xd68d20, "9e817778e4dc620550f2a563e0a07fee", Stage::Pixel, "tint_color_0[0]@0,zwriteout[0]@256"),
    entry(Role::Text, 0xd71130, "58dc89029d68aba187ac5b6912df6cc8", Stage::Pixel, "tint_color_0[0]@0"),
    entry(Role::DynavobgeomLayers, 0xd71af0, "d539048986f7fcf546c442fbceb4abf4", Stage::Pixel, "tint0[0]@0,tint1[0]@16,tint2[0]@32,blend_flags0[0]@48,blend_flags1[0]@64,blend_flags2[0]@80"),
    entry(Role::DynavobgeomBlend, 0xd72748, "5e05de2f97d1de4880adfc84feccf997", Stage::Pixel, "nonlinear[0]@0,basicblend[0]@16,muladd[0]@32,alphathingy[0]@48,doblend[0]@64"),
    entry(Role::Loading, 0xd69b20, "32719268097a54d17285937d579d8bbf", Stage::Pixel, ""),
    entry(Role::LoadingIntensity, 0xd69ec8, "7f1566de7cbe10924e8a832f76a5734a", Stage::Pixel, "intensity[0]@0"),
    entry(Role::LoadingFade, 0xd6a328, "5bd207b90f58b9f7940b3c0e617769c5", Stage::Pixel, "fade[0]@0"),
    entry(Role::DebugLines, 0xd70128, "1543fa03c8ba296e6d8cc2521a1ac018", Stage::Pixel, ""),
    entry(Role::MotionSensor0, 0xd8a900, "14b3e699d0252e0121cb49e948989e6a", Stage::Pixel, "hud_fade[0]@0"),
    entry(Role::MotionSensor1, 0xd8ad60, "8036cf7b92d5ed72801de2a28c403e50", Stage::Pixel, "hud_fade[0]@0"),
    entry(Role::MotionSensor2, 0xd8b1d8, "f1ea556e02c2a5fe380075737d66f101", Stage::Pixel, "hud_fade[0]@0"),
    entry(Role::MotionSensor3, 0xd8b610, "7864b36743d1a09ba29bea9582c02c15", Stage::Pixel, "hud_fade[0]@0"),
    entry(Role::VertexShader0, 0xd8bfc0, "d0f051ddbff9a29527393d1213a37811", Stage::Vertex, "c[208]@0"),
    entry(Role::VertexShader1, 0xd8c808, "c2a226121ef1410daea8db5d619d7a13", Stage::Vertex, "c[208]@0"),
];

/// The entry for `role`.
pub fn entry_for(role: Role) -> &'static Entry {
    MANIFEST.iter().find(|entry| entry.role == role).expect("every role has an entry")
}

/// The entry whose checksum is `checksum`.
pub fn by_checksum(checksum: &Checksum) -> Option<&'static Entry> {
    MANIFEST.iter().find(|entry| &entry.checksum == checksum)
}

/// How a blob was recognised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    /// Its checksum is in the manifest.
    Exact(Role),
    /// Its checksum is unknown, but its stage and reflected constants are
    /// those of exactly one role. Usable, with a log line naming the role.
    Structural(Role),
    /// Neither: the caller keeps its stand-in.
    Unknown,
}

impl Match {
    pub fn role(self) -> Option<Role> {
        match self {
            Match::Exact(role) | Match::Structural(role) => Some(role),
            Match::Unknown => None,
        }
    }
}

/// The role structure alone gives: the one manifest entry with this stage
/// and these constants, when the constants are not empty and no other entry
/// shares them (the two blurs differ by `filter_kernel`'s element count; the
/// motion sensor's four share `hud_fade` and match none).
pub fn structural_role(stage: Stage, constants: &str) -> Option<Role> {
    if constants.is_empty() {
        return None;
    }
    let mut candidates = MANIFEST.iter().filter(|entry| entry.stage == stage && entry.constants == constants);
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first.role)
}

/// Recognise a parsed blob: by checksum, else by structure.
pub fn identify(shader: &Shader) -> Match {
    if let Some(entry) = by_checksum(&shader.checksum) {
        return Match::Exact(entry.role);
    }
    match structural_role(shader.program.stage, &shader.reflection.constants_signature()) {
        Some(role) => Match::Structural(role),
        None => Match::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn the_manifest_has_one_entry_per_role_and_checksum() {
        let roles: BTreeSet<Role> = MANIFEST.iter().map(|entry| entry.role).collect();
        let checksums: BTreeSet<Checksum> = MANIFEST.iter().map(|entry| entry.checksum).collect();
        let addresses: BTreeSet<u32> = MANIFEST.iter().map(|entry| entry.address).collect();
        assert_eq!((roles.len(), checksums.len(), addresses.len()), (51, 51, 51));
        assert_eq!(roles, Role::ALL.into_iter().collect::<BTreeSet<_>>());
        let names: BTreeSet<&str> = Role::ALL.iter().map(|role| role.name()).collect();
        assert_eq!(names.len(), 51);
        let tables: BTreeSet<(Table, u32)> = Role::ALL.iter().map(|role| role.table()).collect();
        assert_eq!(tables.len(), 51);
        assert_eq!(Role::ALL.iter().filter(|role| role.level_preview_needs()).count(), 26);
        assert_eq!(MANIFEST.iter().filter(|entry| entry.stage == Stage::Vertex).count(), 2);
        assert_eq!(by_checksum(&entry_for(Role::ScreenGamma).checksum).unwrap().role, Role::ScreenGamma);
        assert!(by_checksum(&[0u8; 16]).is_none());
    }

    #[test]
    fn structure_names_a_role_only_where_the_constants_are_unique() {
        let gamma = entry_for(Role::ScreenGamma);
        assert_eq!(structural_role(Stage::Pixel, gamma.constants), Some(Role::ScreenGamma));
        // The blurs differ only by the element count.
        assert_eq!(structural_role(Stage::Pixel, "filter_kernel[4]@0"), Some(Role::BloomBlur4));
        assert_eq!(structural_role(Stage::Pixel, "filter_kernel[16]@0"), Some(Role::BloomBlur16));
        // Must not name one: shared constants, none, or the wrong stage.
        assert_eq!(structural_role(Stage::Pixel, "hud_fade[0]@0"), None);
        assert_eq!(structural_role(Stage::Pixel, "fade[0]@0"), None);
        assert_eq!(structural_role(Stage::Pixel, ""), None);
        assert_eq!(structural_role(Stage::Vertex, gamma.constants), None);
        assert_eq!(structural_role(Stage::Vertex, "c[208]@0"), None);
        let unique = MANIFEST.iter().filter(|entry| structural_role(entry.stage, entry.constants).is_some()).count();
        // Research 6 section 4: names alone leave the cbuffer-less blobs and
        // the shared-name groups ambiguous.
        assert_eq!(unique, 22);
    }
}
