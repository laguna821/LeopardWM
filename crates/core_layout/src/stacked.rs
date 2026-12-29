//! Operations on two complete, active workspaces on vertically stacked displays.
use crate::{Rect, Workspace};

/// Windows numbers and primary status are independent of physical placement.
/// Refuse ambiguous layouts rather than selecting an arbitrary pair.
pub fn vertical_pair<M>(monitors: impl IntoIterator<Item = (M, Rect)>) -> Option<[M; 2]> {
    let mut iter = monitors.into_iter();
    let (a, ra) = iter.next()?;
    let (b, rb) = iter.next()?;
    if iter.next().is_some()
        || [ra, rb].iter().any(|r| r.width <= 0 || r.height <= 0)
        || ra.x.max(rb.x) >= ra.right().min(rb.right())
    {
        return None;
    }
    if ra.bottom() <= rb.y {
        Some([a, b])
    } else if rb.bottom() <= ra.y {
        Some([b, a])
    } else {
        None
    }
}

/// Tiled windows use workspace coordinates. Floats store absolute desktop
/// coordinates, including when minimized, so move those with their workspace.
fn move_floats(ws: &mut Workspace, from: Rect, to: Rect) {
    let floats = ws.floating_windows().to_vec();
    for window in floats {
        let mut rect = window.rect;
        let translate = |p: i32, origin: i32, dest: i32, available: i32, size: i32| {
            dest.saturating_add(
                p.saturating_sub(origin)
                    .clamp(0, available.saturating_sub(size).max(0)),
            )
        };
        rect.x = translate(rect.x, from.x, to.x, to.width, rect.width);
        rect.y = translate(rect.y, from.y, to.y, to.height, rect.height);
        ws.update_floating(window.id, rect);
    }
}

/// Exchange the two active slots, preserving column grouping, focused rows,
/// per-row scroll, tabs and minimized state. No window is removed and reinserted.
pub fn exchange(top: &mut Workspace, upper: Rect, bottom: &mut Workspace, lower: Rect) {
    top.stop_animation();
    bottom.stop_animation();
    std::mem::swap(top, bottom);
    move_floats(top, lower, upper);
    move_floats(bottom, upper, lower);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_uses_geometry_in_either_order_and_rejects_ambiguous_displays() {
        let a = (41, Rect::new(-100, -1440, 3440, 1440));
        let b = (3, Rect::new(0, 0, 3440, 1440));
        let c = (22, Rect::new(3440, 0, 3440, 1440));
        assert_eq!(vertical_pair([b, a]), Some([41, 3]));
        assert_eq!(vertical_pair([a, b]), Some([41, 3]));
        assert_eq!(vertical_pair([b, c]), None);
        assert_eq!(vertical_pair([a, c]), None);
        assert_eq!(vertical_pair([b]), None);
        assert_eq!(vertical_pair([a, b, c]), None);
        assert_eq!(vertical_pair([b, b]), None);
    }

    #[test]
    fn two_exchanges_preserve_focus_scroll_columns_and_minimized_floats() {
        let upper = Rect::new(-40, -1440, 3440, 1440);
        let lower = Rect::new(0, 0, 3440, 1392);
        let mut a = Workspace::new();
        let mut b = Workspace::new();
        for id in 1..=5 {
            a.insert_window(id, None).unwrap();
        }
        a.focus_window(2).unwrap();
        a.set_scroll_offset(315.0);
        a.add_floating(6, Rect::new(20, -1400, 350, 282)).unwrap();
        assert!(a.mark_minimized(6));
        b.insert_window(99, None).unwrap();
        let initial_a = serde_json::to_value(&a).unwrap();
        let initial_b = serde_json::to_value(&b).unwrap();
        exchange(&mut a, upper, &mut b, lower);
        assert_eq!(b.focused_visible_window(), Some(2));
        assert_eq!(b.scroll_offset(), 315.0);
        assert_eq!(b.floating_windows()[0].rect, Rect::new(60, 40, 350, 282));
        assert!(b.is_minimized(6));
        assert_eq!(a.focused_visible_window(), Some(99));
        exchange(&mut a, upper, &mut b, lower);
        assert_eq!(serde_json::to_value(&a).unwrap(), initial_a);
        assert_eq!(serde_json::to_value(&b).unwrap(), initial_b);
    }

    #[test]
    fn empty_desktop_and_smaller_work_area_keep_floats_reachable() {
        let mut a = Workspace::new();
        let mut b = Workspace::new();
        a.add_floating(4, Rect::new(2890, -360, 540, 350)).unwrap();
        exchange(
            &mut a,
            Rect::new(0, -1440, 3440, 1440),
            &mut b,
            Rect::new(0, 0, 1920, 1040),
        );
        assert!(a.is_empty());
        assert_eq!(b.floating_windows()[0].rect, Rect::new(1380, 690, 540, 350));
        assert_eq!(b.floating_count(), 1);
    }

    #[test]
    fn many_repeated_steps_wrap_without_moving_the_other_strip() {
        let mut a = Workspace::new();
        let mut b = Workspace::new();
        for id in 1..=7 {
            a.insert_window(id, None).unwrap();
        }
        b.insert_window(88, None).unwrap();
        a.focus_window(1).unwrap();
        for _ in 0..71 {
            a.focus_right_with_wrap(true);
            a.ensure_focused_visible_animated(3440);
        }
        assert_eq!(a.focused_visible_window(), Some(2));
        for _ in 0..72 {
            a.focus_left_with_wrap(true);
            a.ensure_focused_visible_animated(3440);
        }
        a.stop_animation();
        assert_eq!(a.focused_visible_window(), Some(7));
        assert_eq!(b.focused_visible_window(), Some(88));
    }
}
