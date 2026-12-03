/// Pick the rightmost free slot before the notification area. All coordinates
/// are physical screen pixels; overlapping Explorer controls are common.
pub(super) fn nearest_slot(
    left: i32,
    tray_left: i32,
    width: i32,
    gap: i32,
    occupied: &mut [(i32, i32)],
) -> Option<i32> {
    occupied.sort_unstable_by_key(|&(start, _)| std::cmp::Reverse(start));
    let mut right = tray_left - gap;
    for &(start, end) in occupied.iter() {
        if end <= left || start >= tray_left || end <= start {
            continue;
        }
        if end.saturating_add(gap) <= right - width {
            // An earlier but wider control may span this candidate.
            continue;
        }
        right = right.min(start.saturating_sub(gap));
    }
    let start = right - width;
    (start >= left).then_some(start)
}

#[cfg(test)]
mod tests {
    use super::nearest_slot;

    #[test]
    fn uses_space_next_to_tray_or_nearest_gap_to_its_left() {
        assert_eq!(nearest_slot(0, 900, 60, 4, &mut [(0, 460)]), Some(836));
        assert_eq!(nearest_slot(0, 900, 60, 4, &mut [(0, 460), (848, 899)]), Some(784));
    }

    #[test]
    fn respects_overlapping_controls_and_an_exact_fit() {
        let mut controls = [(0, 570), (650, 740), (720, 860), (800, 815)];
        assert_eq!(nearest_slot(0, 880, 72, 4, &mut controls), Some(574));
        assert_eq!(nearest_slot(0, 880, 73, 4, &mut controls), None);
    }

    #[test]
    fn preserves_screen_coordinates_and_does_not_cross_the_monitor_edge() {
        assert_eq!(nearest_slot(-1024, -140, 64, 6, &mut [(-210, -130)]), Some(-280));
        assert_eq!(nearest_slot(-300, -140, 90, 6, &mut [(-216, -130)]), None);
    }
}
