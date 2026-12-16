//! Game-data markers and volumes (plan §1.5, P2-A): player starts,
//! netgame flags and equipment, spawn zones, trigger and named location
//! volumes, cutscene flags, camera points, decals and comments, as overlay
//! kinds. The lines, labels and pickable shapes are the engine's
//! (`blam_render::render::old_render_debug`, Ares
//! `render_debug_trigger_volumes`, `render_debug_scenario_comments`); this
//! file holds the kinds, their toggles and the kit test.

use blam_tags::game::GameId;
use blam_render::render::old_render_debug::{Marker, draw};

use super::{CARD_CINEMATICS, CARD_COMMENTS, CARD_NETGAME, CARD_VOLUMES, OverlayCx, OverlayKey, OverlayKind, OverlayOut};
use crate::app::model_preview::next::host::sidebar::{CardId, GameSet};

pub const PLAYER_STARTS: OverlayKey = OverlayKey("player_starts");
pub const NETGAME_FLAGS: OverlayKey = OverlayKey("netgame_flags");
pub const NETGAME_EQUIPMENT: OverlayKey = OverlayKey("netgame_equipment");
pub const SPAWN_ZONES: OverlayKey = OverlayKey("spawn_zones");
pub const TRIGGER_VOLUMES: OverlayKey = OverlayKey("trigger_volumes");
pub const NAMED_VOLUMES: OverlayKey = OverlayKey("named_volumes");
pub const CUTSCENE_FLAGS: OverlayKey = OverlayKey("cutscene_flags");
pub const CAMERA_POINTS: OverlayKey = OverlayKey("camera_points");
pub const DECALS: OverlayKey = OverlayKey("decals");
pub const COMMENTS: OverlayKey = OverlayKey("comments");

const CE_H2: GameSet = GameSet::from_games(&[GameId::HaloCe, GameId::Halo2]);
const H2_TO_OD: GameSet = GameSet::from_games(&[GameId::Halo2, GameId::Halo3, GameId::Halo3Odst]);
const R_ON: GameSet = GameSet::from_games(&[GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);

const fn kind(key: OverlayKey, label: &'static str, card: CardId, games: GameSet, default_on: bool, build: super::BuildFn) -> OverlayKind {
    OverlayKind { key, label, card, games, default_on, dynamic: false, build }
}

pub const KINDS: &[OverlayKind] = &[
    kind(PLAYER_STARTS, "Player starting locations", CARD_NETGAME, GameSet::ALL, true, |cx, out| build(Marker::PlayerStart, cx, out)),
    kind(NETGAME_FLAGS, "Netgame flags", CARD_NETGAME, CE_H2, false, |cx, out| build(Marker::NetgameFlag, cx, out)),
    kind(NETGAME_EQUIPMENT, "Netgame equipment", CARD_NETGAME, CE_H2, false, |cx, out| build(Marker::NetgameEquipment, cx, out)),
    kind(SPAWN_ZONES, "Spawn zones", CARD_NETGAME, H2_TO_OD, false, |cx, out| {
        build(Marker::RespawnZone, cx, out);
        build(Marker::InitialSpawnZone, cx, out);
    }),
    kind(TRIGGER_VOLUMES, "Trigger volumes", CARD_VOLUMES, GameSet::ALL, false, |cx, out| build(Marker::TriggerVolume, cx, out)),
    kind(NAMED_VOLUMES, "Named location volumes", CARD_VOLUMES, R_ON, false, |cx, out| build(Marker::NamedVolume, cx, out)),
    kind(CUTSCENE_FLAGS, "Cutscene flags", CARD_CINEMATICS, GameSet::ALL, false, |cx, out| build(Marker::CutsceneFlag, cx, out)),
    kind(CAMERA_POINTS, "Camera points", CARD_CINEMATICS, GameSet::ALL, false, |cx, out| build(Marker::CameraPoint, cx, out)),
    kind(DECALS, "Decal outlines", CardId::LAYERS, GameSet::ALL, false, |cx, out| build(Marker::Decal, cx, out)),
    kind(COMMENTS, "Comments", CARD_COMMENTS, GameSet::ALL, true, |cx, out| build(Marker::Comment, cx, out)),
];

fn build(marker: Marker, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let document = cx.document.map(|tag| tag.root());
    draw(marker, cx.elements(marker.block()), &|s| cx.hides(s), document, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Per kind, on the kits' gate levels (merged as the engine merges
    /// them): a level that has the kind's elements draws its first one, its
    /// colour lands at the element's projection; a level that lacks them
    /// draws nothing, and the same shot stays black (the control). Prints
    /// what each level holds.
    #[test]
    fn each_kind_draws_on_a_level_that_has_it_and_not_on_one_that_lacks_it() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use crate::app::model_preview::next::editor::selection::project_to_screen;
        use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
        use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
        use blam_render::render::render_debug::{OverlayInput, OverlayRenderer};
        use blam_sim::scenario::scenario_subjects::{SubjectTable, read_subjects_merged};

        const LEVELS: &[(GameId, &str)] = &[
            (GameId::HaloCe, "levels\\a10\\a10"),
            (GameId::HaloCe, "levels\\test\\beavercreek\\beavercreek"),
            (GameId::Halo2, "scenarios\\solo\\07a_highcharity\\07a_highcharity"),
            (GameId::Halo2, "scenarios\\multi\\ascension\\ascension"),
            (GameId::Halo3, "levels\\multi\\guardian\\guardian"),
            (GameId::Halo3, "levels\\solo\\040_voi\\040_voi"),
            (GameId::Halo3Odst, "levels\\atlas\\sc100\\sc100"),
            (GameId::HaloReach, "levels\\solo\\m60\\m60"),
            (GameId::HaloReach, "levels\\multi\\52_ivory_tower\\52_ivory_tower"),
            (GameId::Halo4, "levels\\multi\\ca_warhouse\\ca_warhouse"),
        ];
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut tables: Vec<(String, SubjectTable)> = Vec::new();
        for &(game, scenario) in LEVELS {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                eprintln!("skip {scenario}: {} missing", file.display());
                continue;
            }
            let provider = crate::core::source::store::loose_tags(&tags, game, &definitions);
            let table = read_subjects_merged(&provider, scenario).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
            let counts: Vec<String> = Marker::ALL.iter().map(|m| format!("{:?} {}", m, table.count(m.block()))).collect();
            println!("{scenario}: {}", counts.join(", "));
            tables.push((scenario.to_owned(), table));
        }
        if tables.len() < 2 {
            eprintln!("skip: fewer than two gate levels in the kits");
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("markers") else { return };
        const SIZE: [u32; 2] = [320, 240];
        let targets = SceneTargets::new(gpu, SIZE);
        let renderer = OverlayRenderer::new(gpu, targets.depth.format);
        let shoot = |view: &blam_sim::render::render_view::View, out: &OverlayOut| -> Vec<u8> {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("markers test") });
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("markers test clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &targets.ldr.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &targets.depth.view,
                        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                        stencil_ops: targets.depth.format.has_stencil_aspect().then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            renderer.draw(gpu, &mut encoder, &targets, view, &OverlayInput { lines: out.lines.clone(), see_through: false, ..OverlayInput::default() });
            gpu.queue.submit([encoder.finish()]);
            read_back_rgba8(gpu, &targets.ldr)
        };
        // Lit pixels within 24 px of `at` (y down), in GL rows.
        let lit_near = |pixels: &[u8], at: [f32; 2]| -> usize {
            let (cx, cy) = (at[0].round() as i64, (SIZE[1] as f32 - at[1]).round() as i64);
            let mut lit = 0;
            for y in (cy - 24).max(0)..(cy + 24).min(i64::from(SIZE[1])) {
                for x in (cx - 24).max(0)..(cx + 24).min(i64::from(SIZE[0])) {
                    let i = (y as usize * SIZE[0] as usize + x as usize) * 4;
                    if pixels[i] > 40 || pixels[i + 1] > 40 || pixels[i + 2] > 40 {
                        lit += 1;
                    }
                }
            }
            lit
        };
        for marker in Marker::ALL {
            let with = tables.iter().find(|(_, t)| t.count(marker.block()) > 0);
            let without = tables.iter().find(|(_, t)| t.count(marker.block()) == 0);
            let (Some((with_name, with)), Some((without_name, without))) = (with, without) else {
                println!("{marker:?}: not checked (has it {}, lacks it {})", with.is_some(), without.is_some());
                continue;
            };
            let first = &with.block(marker.block()).expect("counted").elements[0];
            let mut out = OverlayOut::default();
            draw(marker, std::slice::from_ref(first), &|_| false, None, &mut out);
            assert!(!out.lines.is_empty(), "{marker:?} on {with_name}: lines");
            // Three units back along +x from the element, looking at it.
            let p = [first.position.x, first.position.y, first.position.z];
            let camera = FlyingCamera { position: blam_tags::math::RealPoint3d { x: p[0] - 3.0, y: p[1], z: p[2] }, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
            let view = camera.view(SIZE);
            let at = project_to_screen(&view, p).expect("ahead");
            let shown = shoot(&view, &out);
            assert!(lit_near(&shown, at) > 0, "{marker:?} on {with_name}: its colour at {at:?}");
            let mut none = OverlayOut::default();
            let lacking = without.block(marker.block()).map_or(&[][..], |b| b.elements.as_slice());
            draw(marker, lacking, &|_| false, None, &mut none);
            assert!(none.is_empty(), "control: {marker:?} on {without_name} draws nothing");
            assert_eq!(lit_near(&shoot(&view, &none), at), 0, "control: {marker:?} on {without_name}: nothing lit");
            println!("{marker:?}: drawn on {with_name} ({} lit px), none on {without_name}", lit_near(&shown, at));
        }
    }
}
