//! The app frame's pass number, the same in every window.

/// The number of the app frame being drawn: the root viewport's completed
/// passes. egui counts passes per viewport (`Context::cumulative_pass_nr`
/// answers for the viewport being drawn), and every window Baboon shows is
/// drawn inside the root's pass, so the root's count is the one number that
/// means "this frame" in all of them. Anything that remembers the pass it was
/// last drawn or asked on (draft commits, hover and wheel memos, caches swept
/// by age) reads it here, or a field drawn in one window would look undrawn
/// from another.
pub(in crate::app) fn frame_pass(ctx: &egui::Context) -> u64 {
    ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT)
}
