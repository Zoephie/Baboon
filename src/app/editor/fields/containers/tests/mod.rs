use super::*;

mod block;
mod block_control;
mod block_index_row;
mod block_selector;
mod chrome;
mod fields;
mod jump;
mod labels;
mod names;

#[test]
fn combo_scroll_next_index_clamps_and_uses_delta_direction() {
    assert_eq!(combo_scroll_next_index(1, 3, 1), Some(2));
    assert_eq!(combo_scroll_next_index(1, 3, 120), Some(2));
    assert_eq!(combo_scroll_next_index(1, 3, -1), Some(0));
    assert_eq!(combo_scroll_next_index(1, 3, -120), Some(0));
    assert_eq!(combo_scroll_next_index(0, 3, -1), None);
    assert_eq!(combo_scroll_next_index(2, 3, 1), None);
    assert_eq!(combo_scroll_next_index(0, 0, 1), None);
}

#[test]
fn a_wheel_from_out_of_range_lands_on_the_nearest_end() {
    assert_eq!(combo_scroll_next_i64(500, -1, 9, -1), Some(9));
    assert_eq!(combo_scroll_next_i64(500, -1, 9, 1), None);
    assert_eq!(combo_scroll_next_i64(-5, 0, 9, 1), Some(0));
    assert_eq!(combo_scroll_next_i64(-5, 0, 9, -1), None);
    assert_eq!(combo_scroll_next_i64(3, 0, 9, 1), Some(4));
    assert_eq!(combo_scroll_next_i64(9, 0, 9, 1), None);
}
