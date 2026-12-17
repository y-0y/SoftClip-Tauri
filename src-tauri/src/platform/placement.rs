/// The panel positions the *outer* window, but sizes only its client area.
/// Keep the native caption and resize handles on-screen at the target DPI.
pub(super) fn fit(
    work: (i32, i32, i32, i32),
    frame: (i32, i32),
    dpi: u32,
    size: (i32, i32),
) -> (i32, i32, u32, u32) {
    let (left, top, right, bottom) = work;
    let px = |dip: i32| (dip * dpi as i32 + 48) / 96;
    let available = (right - left - frame.0, bottom - top - frame.1);
    let fit = |desired, minimum, space| px(desired).min(space - 2 * px(12)).max(px(minimum));
    let width = fit(size.0, 440, available.0);
    let height = fit(size.1, 340, available.1);
    (
        left + (available.0 - width).max(0) / 2,
        top + ((available.1 - height).max(0) / 3).min(px(96)),
        width as u32,
        height as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn native_frame_fits_secondary_monitor_at_each_scale() {
        for dpi in [96, 120, 144, 168, 192] {
            let frame = (16 * dpi / 96, 40 * dpi / 96);
            let (x, y, w, h) = fit((-1366, 45, 0, 813), frame, dpi as u32, (860, 660));
            assert!(x >= -1366 && y >= 45);
            assert!(x + w as i32 + frame.0 <= 0);
            assert!(y + h as i32 + frame.1 <= 813);
            assert!(w as i32 >= 440 * dpi / 96 && h as i32 >= 340 * dpi / 96);
        }
    }

    #[test]
    fn user_size_is_logical_and_small_displays_keep_caption_visible() {
        let (_, _, w, h) = fit((20, 0, 2560, 1400), (24, 60), 144, (740, 520));
        assert_eq!((w, h), (1110, 780));
        let (x, y, _, _) = fit((10, -540, 810, 0), (32, 80), 192, (860, 660));
        assert_eq!((x, y), (10, -540));
    }
}
