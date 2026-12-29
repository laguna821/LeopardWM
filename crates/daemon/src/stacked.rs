//! A vertical exchange is one layout change. Both workspaces remain live:
//! changing numbered workspaces would park one strip and lose its focus.
use crate::helpers::ScaledLayoutParams;
use crate::layout_apply::LayoutApplyOutcome;
use crate::monitors::apply_reconciled_geometry_to_workspace;
use crate::state::AppState;
use leopardwm_core_layout::{stacked, Visibility, Workspace};
use leopardwm_ipc::IpcResponse;
use leopardwm_platform_win32::MonitorId;
use std::time::{Duration, Instant};

/// Refuse repeated restore attempts until a non-zoomed event is seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripZoom {
    Pending(bool),
    Refused,
}

struct Slot {
    monitor: MonitorId,
    index: usize,
    workspace: Workspace,
    floating: Option<u64>,
}

impl Slot {
    fn read(state: &AppState, monitor: MonitorId) -> Result<Self, &'static str> {
        let index = state.active_workspace_idx(monitor);
        let workspace = state
            .workspaces
            .get(&monitor)
            .and_then(|slots| slots.get(index))
            .ok_or("Active workspace is unavailable")?;
        if workspace.is_fullscreen()
            || workspace
                .all_window_ids()
                .iter()
                .any(|&w| state.is_application_fullscreen(w))
        {
            return Err("Exit fullscreen before swapping the displays");
        }
        let floating = if monitor == state.focused_monitor {
            state.focused_floating_window()
        } else {
            state.floating_focus.get(&(monitor, index)).copied()
        };
        Ok(Self {
            monitor,
            index,
            workspace: workspace.clone(),
            floating,
        })
    }

    fn fit(&mut self, state: &AppState, from: MonitorId) {
        let dest = &state.monitors[&self.monitor];
        let width = dest.work_area.width;
        let mut params = ScaledLayoutParams::from_config(
            &state.config.layout,
            &state.config.appearance,
            dest.scale_factor,
            width,
            dest.is_primary,
        );
        // Row membership follows the strip, even if the two active slots
        // have different numbers and different default row counts.
        if let Some(shares) = params.row_shares_by_workspace.get_mut(self.index) {
            *shares = self.workspace.row_shares().to_vec();
        }
        apply_reconciled_geometry_to_workspace(
            &mut self.workspace,
            self.index,
            &params,
            state.viewport_width_for(from),
            width,
            true,
        );
    }

    /// Both slots were checked before either write. Keep the displaced
    /// originals so a failed initial apply can restore the exact old state.
    fn install(&mut self, state: &mut AppState) {
        let old = &mut state.workspaces.get_mut(&self.monitor).unwrap()[self.index];
        std::mem::swap(old, &mut self.workspace);
        let key = (self.monitor, self.index);
        self.floating = match self.floating {
            Some(hwnd) => state.floating_focus.insert(key, hwnd),
            None => state.floating_focus.remove(&key),
        };
    }
}

impl AppState {
    /// The native maximize button and a title-bar double click both set
    /// IsZoomed. A zoomed HWND ignores tiled placements, so first restore it
    /// without activating it. Only commit the new width on confirmed success.
    pub(crate) fn request_strip_zoom(
        &mut self,
        hwnd: u64,
        queue: &mut impl FnMut(u64) -> Result<bool, leopardwm_platform_win32::Win32Error>,
        is_maximized: &mut impl FnMut(u64) -> bool,
    ) -> bool {
        if !self.stacked_lab
            || self.paused
            || self.overview_open
            || self.display_change_pending
            || self.drag_state.is_some()
            || self.resize_hwnd.is_some()
            || self.is_application_fullscreen(hwnd)
            || self.pending_maximized_admission_restores.contains(&hwnd)
        {
            return false;
        }
        if !is_maximized(hwnd) {
            self.strip_zoom_requests.remove(&hwnd);
            return false;
        }
        let Some((monitor, index)) = self.find_window_workspace(hwnd) else {
            return false;
        };
        let ws = &self.workspaces[&monitor][index];
        if index != self.active_workspace_idx(monitor)
            || ws.is_fullscreen()
            || ws.is_minimized(hwnd)
            || ws.is_floating(hwnd)
            || self.strip_zoom_requests.contains_key(&hwnd)
        {
            return false;
        }
        // A foreground change can arrive just after the maximize notification.
        // Do not select an unrelated window that zoomed in the background.
        if ws.focused_visible_window() != Some(hwnd) && self.lab_foreground() != Some(hwnd) {
            return false;
        }
        let enabled = !ws.strip_maximized();
        self.post_admission_maximize_restore_eligible.remove(&hwnd);
        self.observe_tiled_window_maximized(hwnd);
        if !self.queue_maximized_admission_restore(hwnd, Instant::now(), queue, is_maximized)
            || !self.pending_maximized_admission_restores.contains(&hwnd)
        {
            self.strip_zoom_requests.insert(hwnd, StripZoom::Refused);
            return false;
        }
        self.strip_zoom_requests
            .insert(hwnd, StripZoom::Pending(enabled));
        let _ = self.workspaces.get_mut(&monitor).unwrap()[index].focus_window(hwnd);
        true
    }

    /// Called only after the existing managed-lifetime check. Never refocus
    /// the old HWND here: an arrow or a workspace swap may already have won.
    pub(crate) fn finish_strip_zoom(&mut self, hwnd: u64, still_zoomed: bool) {
        let Some(StripZoom::Pending(enabled)) = self.strip_zoom_requests.remove(&hwnd) else {
            return;
        };
        if still_zoomed {
            self.strip_zoom_requests.insert(hwnd, StripZoom::Refused);
            return;
        }
        if self.paused || self.is_application_fullscreen(hwnd) {
            return;
        }
        let Some((monitor, index)) = self.find_window_workspace(hwnd) else {
            return;
        };
        let width = self.viewport_width_for(monitor);
        let ws = &mut self.workspaces.get_mut(&monitor).unwrap()[index];
        if !ws.is_fullscreen() && !ws.is_floating(hwnd) && !ws.is_minimized(hwnd) {
            ws.set_strip_maximized(enabled, width);
        }
    }

    /// A key can outrun the window-location event, especially during a resize.
    pub(crate) fn check_zoom_before_scrolling(&mut self) {
        let Some(hwnd) = self
            .focused_workspace()
            .and_then(Workspace::focused_visible_window)
        else {
            return;
        };
        if self.native_window_is_maximized(hwnd) {
            self.request_strip_zoom(
                hwnd,
                &mut leopardwm_platform_win32::queue_maximized_window_restore,
                &mut leopardwm_platform_win32::is_window_maximized,
            );
        }
    }

    fn lab_foreground(&self) -> Option<u64> {
        #[cfg(test)]
        {
            self.injected_foreground_hwnd.flatten()
        }
        #[cfg(not(test))]
        {
            leopardwm_platform_win32::get_foreground_window()
        }
    }

    fn stacked_pair(&self) -> Option<[MonitorId; 2]> {
        stacked::vertical_pair(self.monitors.values().map(|m| (m.id, m.rect)))
    }

    // One wheel flick can produce many ticks. Keyboard presses bypass this gate.
    pub(crate) fn accept_swap_scroll(&mut self, now: Instant) -> bool {
        self.last_swap_scroll
            .replace(now)
            .is_none_or(|last| now.saturating_duration_since(last) >= Duration::from_millis(240))
    }

    // Only used by the portable profile. Ordinary clicks remain usable upstairs.
    pub(crate) fn select_lower_strip(&mut self) {
        let Some([_, lower]) = self.stacked_pair() else {
            return;
        };
        if self.focused_monitor != lower {
            if let Some(id) = self.focused_floating_window() {
                self.floating_focus.insert(
                    (
                        self.focused_monitor,
                        self.active_workspace_idx(self.focused_monitor),
                    ),
                    id,
                );
            }
            self.focused_monitor = lower;
            self.pending_workspace_switch_focus = None;
            self.pending_last_window_departure = None;
            self.previous_focused_hwnd = self.lower_float();
        }
        if self
            .focused_workspace()
            .is_some_and(|ws| ws.focused_visible_window().is_some())
        {
            // A floating tool palette should not trap the strip navigator.
            if let Some(id) = self.focused_floating_window() {
                self.floating_focus
                    .insert((lower, self.active_workspace_idx(lower)), id);
                self.previous_focused_hwnd = None;
            }
        } else {
            self.previous_focused_hwnd = self.lower_float();
            if self.previous_focused_hwnd.is_none() {
                self.focus_empty_lower_monitor();
            }
        }
    }

    fn lower_float(&self) -> Option<u64> {
        let ws = self.focused_workspace()?;
        let key = (
            self.focused_monitor,
            self.active_workspace_idx(self.focused_monitor),
        );
        self.floating_focus
            .get(&key)
            .copied()
            .filter(|id| ws.is_floating(*id) && !ws.is_minimized(*id))
            .or_else(|| {
                ws.focused_visible_window()
                    .is_none()
                    .then(|| {
                        ws.floating_windows()
                            .iter()
                            .rev()
                            .find(|f| !ws.is_minimized(f.id))
                            .map(|f| f.id)
                    })
                    .flatten()
            })
    }

    /// The old foreground may now be active *upstairs*, so the usual release
    /// of parked windows alone is insufficient for an empty lower workspace.
    fn focus_empty_lower_monitor(&mut self) {
        let Some(hwnd) = self.lab_foreground() else {
            return;
        };
        if self
            .find_window_workspace(hwnd)
            .is_some_and(|(m, _)| m != self.focused_monitor)
        {
            self.release_foreground_to_placeholder(hwnd);
        }
    }

    fn prepare_vertical_swap(&self) -> Result<[Slot; 2], &'static str> {
        if self.paused
            || self.overview_open
            || self.drag_state.is_some()
            || self.pending_idle_layout_reapply
        {
            return Err("Finish dragging, close overview or resume LeopardWM before swapping");
        }
        let [top, bottom] = self.stacked_pair().ok_or(
            "Arrange exactly two extended displays one above the other in Windows Settings",
        )?;
        let mut a = Slot::read(self, top)?;
        let mut b = Slot::read(self, bottom)?;
        stacked::exchange(
            &mut a.workspace,
            self.monitors[&top].work_area,
            &mut b.workspace,
            self.monitors[&bottom].work_area,
        );
        std::mem::swap(&mut a.floating, &mut b.floating);
        a.fit(self, bottom);
        b.fit(self, top);
        Ok([a, b])
    }

    pub(crate) fn swap_vertical_workspaces(&mut self) -> IpcResponse {
        let mut slots = match self.prepare_vertical_swap() {
            Ok(slots) => slots,
            Err(reason) => return IpcResponse::error(reason),
        };
        self.settle_interrupted_animations_for_recovery();
        let old_focus = (self.focused_monitor, self.previous_focused_hwnd);
        let mut starts = std::collections::HashMap::new();
        let duration = self.config.animation.workspace_switch_duration_ms;
        if !self.reduce_motion && duration > 0 {
            for slot in &slots {
                for p in self.workspace_placements(slot.monitor, slot.index) {
                    if p.visibility == Visibility::Visible {
                        starts.insert(p.window_id, p.rect);
                    }
                }
            }
        }
        for slot in &mut slots {
            slot.install(self);
        }
        self.focused_monitor = slots[1].monitor;
        self.previous_focused_hwnd = self.lower_float();
        if !starts.is_empty() {
            self.start_workspace_switch_transition(starts, Default::default(), duration);
            if let Some(transition) = self.layout_transition.as_mut() {
                self.vertical_slide = true;
                transition.defer_focus_border = true;
            }
            self.hide_border();
        }
        if let Err(error) =
            self.apply_layout_before_focus_sync()
                .and_then(|outcome| match outcome {
                    LayoutApplyOutcome::Completed => Ok(()),
                    LayoutApplyOutcome::DeferredByRecoveryBarrier => {
                        anyhow::bail!("Layout recovery is pending")
                    }
                })
        {
            self.abort_layout_transition();
            for slot in &mut slots {
                slot.install(self);
            }
            (self.focused_monitor, self.previous_focused_hwnd) = old_focus;
            let _ = self.apply_layout_forced();
            return IpcResponse::error(format!("Could not swap workspaces: {error}"));
        }
        self.pending_workspace_switch_focus = None;
        self.pending_last_window_departure = None;
        self.pending_sticky_refocus = None;
        for slot in &slots {
            self.clear_pending_inactive_parks_for_workspace(slot.monitor, slot.index);
        }
        self.sync_taskbar_buttons();
        self.sync_foreground_window();
        if self.previous_focused_hwnd.is_none() {
            self.focus_empty_lower_monitor();
        }
        IpcResponse::Ok
    }
}

#[derive(Default)]
pub(crate) struct ArrowRepeat {
    held: Option<HeldArrow>,
}

#[derive(Clone, Copy)]
struct HeldArrow {
    key: leopardwm_platform_win32::HotkeyEvent,
    generation: u64,
    epoch: u64,
    due: tokio::time::Instant,
}

impl ArrowRepeat {
    /// The daemon keeps at most one deadline. Slow frames cannot accumulate
    /// stale repeat messages. No timers or polling when the arrows are idle.
    pub(crate) async fn next(
        &mut self,
        rx: &mut tokio::sync::mpsc::Receiver<crate::DaemonEvent>,
        hotkeys: &crate::HotkeyState,
        enabled: bool,
    ) -> Option<crate::DaemonEvent> {
        use crate::DaemonEvent;
        use leopardwm_ipc::IpcCommand;
        use leopardwm_platform_win32::held_horizontal_arrow;
        use tokio::time::{sleep_until, Instant};

        let event = if let Some(arrow) = self.held {
            tokio::select! {
                event = rx.recv() => event?,
                _ = sleep_until(arrow.due) => {
                    if hotkeys.generation == arrow.generation
                        && held_horizontal_arrow(arrow.key.id,arrow.generation) == Some(arrow.epoch)
                    {
                        self.held = Some(HeldArrow { due: Instant::now() + Duration::from_millis(85), ..arrow });
                        return Some(DaemonEvent::Hotkey(arrow.key,None,arrow.generation));
                    }
                    self.held = None;
                    rx.recv().await?
                }
            }
        } else {
            rx.recv().await?
        };
        if enabled {
            match &event {
                DaemonEvent::Hotkey(key, _, generation) => {
                    self.held = None;
                    if *generation == hotkeys.generation
                        && matches!(
                            hotkeys.mapping.get(&key.id),
                            Some(IpcCommand::FocusLeft | IpcCommand::FocusRight)
                        )
                    {
                        self.held =
                            held_horizontal_arrow(key.id, *generation).map(|epoch| HeldArrow {
                                key: *key,
                                generation: *generation,
                                epoch,
                                due: Instant::now() + Duration::from_millis(190),
                            });
                    }
                }
                DaemonEvent::Gesture(..)
                | DaemonEvent::Overview(..)
                | DaemonEvent::Tray(..)
                | DaemonEvent::RecordedHotkey { .. } => self.held = None,
                _ => {}
            }
        }
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, state::TestApplyPlacementsBehavior};
    use leopardwm_core_layout::Rect;
    use leopardwm_ipc::IpcCommand;
    use leopardwm_platform_win32::MonitorInfo;

    fn fixture() -> AppState {
        let monitor = |id, y| {
            let rect = Rect::new(0, y, 3440, 1440);
            MonitorInfo {
                id,
                rect,
                work_area: rect,
                is_primary: id == 41,
                device_name: format!("DISPLAY{id}"),
                monitor_path: None,
                scale_factor: 1.0,
            }
        };
        let mut config = Config::default();
        config.appearance.active_border = false;
        config.animation.workspace_switch_duration_ms = 170;
        let mut s = AppState::new_with_config(config, vec![monitor(3, 0), monitor(41, -1440)]);
        s.stacked_lab = true;
        s.reduce_motion = false;
        s.injected_apply_placements_behavior =
            Some(TestApplyPlacementsBehavior::SleepAndSucceed(Duration::ZERO));
        s.injected_foreground_hwnd = Some(None);
        s
    }

    #[test]
    fn profile_resolves_both_chords_and_leaves_smooth_alone() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../profiles/stacked-lab.toml");
        let mut config = Config::load_from_path(&path).unwrap();
        assert!(config.validate().is_empty());
        let resolved = crate::hotkey_resolution::resolve_hotkeys(&config.hotkeys);
        assert!(resolved.issues.is_empty(), "{:?}", resolved.issues);
        assert!(resolved.bindings.iter().any(|b| b.executable
            && b.binding == "Ctrl+Alt+M"
            && b.command == IpcCommand::MaximizeColumn));
        assert!(config.layout.single_column_full_width);
        assert!(!config.layout.center_past_edges);
        assert_eq!(
            config.layout.centering_mode,
            crate::config::CenteringModeConfig::JustInView
        );
        for (scale, gap, margin) in [(1.0, 8, 16), (1.25, 10, 20), (1.5, 12, 24)] {
            let layout = ScaledLayoutParams::from_config(
                &config.layout,
                &config.appearance,
                scale,
                3440,
                false,
            );
            assert_eq!(layout.default_column_width * 2 + gap, 3440);
            assert_eq!(
                (layout.outer_gap_top, layout.outer_gap_bottom),
                (margin, margin)
            );
        }
        for modifier in ["Win", "Ctrl+Alt"] {
            for (key, cmd) in [
                ("Up", IpcCommand::SwapVerticalWorkspaces),
                ("Down", IpcCommand::SwapVerticalWorkspaces),
                ("Left", IpcCommand::FocusLeft),
                ("Right", IpcCommand::FocusRight),
            ] {
                assert!(resolved.bindings.iter().any(|b| b.executable
                    && b.binding == format!("{modifier}+{key}")
                    && b.command == cmd));
            }
        }
        assert_eq!(
            config.window_rules[0].action,
            crate::config::WindowAction::Ignore
        );
        assert_eq!(
            config.window_rules[0].match_executable.as_deref(),
            Some("Smooth.exe")
        );
        assert_eq!(config.gestures.scroll_up, "swap_vertical_workspaces");
        assert_eq!(config.gestures.scroll_down, "swap_vertical_workspaces");
    }

    #[test]
    fn only_active_slots_swap_and_focus_returns_downstairs_both_ways() {
        let mut s = fixture();
        s.ensure_workspace_exists(41, 1);
        s.set_active_workspace_with_history(41, 1);
        let upper = s.workspaces.get_mut(&41).unwrap();
        upper[0].insert_window(12, None).unwrap();
        upper[1].insert_window(13, None).unwrap();
        s.workspaces.get_mut(&3).unwrap()[0]
            .insert_window(20, None)
            .unwrap();
        for (up, down) in [(20, 13), (13, 20)] {
            assert_eq!(
                s.handle_command(IpcCommand::SwapVerticalWorkspaces),
                IpcResponse::Ok
            );
            assert_eq!(s.focused_monitor, 3);
            assert_eq!(s.previous_focused_hwnd, Some(down));
            assert_eq!(s.active_workspace_idx(41), 1);
            assert_eq!(s.active_workspace_idx(3), 0);
            assert_eq!(s.workspaces[&41][0].focused_visible_window(), Some(12));
            assert_eq!(s.workspaces[&41][1].focused_visible_window(), Some(up));
            assert_eq!(s.workspaces[&3][0].focused_visible_window(), Some(down));
            assert!(s.vertical_slide);
            assert_eq!(s.layout_transition.as_ref().unwrap().start_rects.len(), 2);
            s.abort_layout_transition();
            assert!(!s.vertical_slide);
        }
    }

    #[test]
    fn empty_destination_hands_input_to_lower_placeholder() {
        let mut s = fixture();
        s.focused_monitor = 3;
        s.injected_foreground_hwnd = Some(Some(7));
        s.workspaces.get_mut(&3).unwrap()[0]
            .insert_window(7, None)
            .unwrap();
        assert_eq!(s.swap_vertical_workspaces(), IpcResponse::Ok);
        assert_eq!(s.focused_monitor, 3);
        assert_eq!(s.previous_focused_hwnd, None);
        assert_eq!(
            s.foreground_release_requests.last(),
            Some(&(7, s.monitors[&3].work_area))
        );
    }

    #[test]
    fn fullscreen_or_absent_slot_cannot_partially_swap() {
        let mut s = fixture();
        let top = &mut s.workspaces.get_mut(&41).unwrap()[0];
        top.insert_window(5, None).unwrap();
        top.toggle_fullscreen();
        assert!(s.prepare_vertical_swap().is_err());
        s.workspaces.get_mut(&41).unwrap()[0].toggle_fullscreen();
        s.workspaces.remove(&3);
        assert!(s.prepare_vertical_swap().is_err());
        assert_eq!(s.workspaces[&41][0].focused_visible_window(), Some(5));
        assert_eq!(s.focused_monitor, 41);
    }

    #[test]
    fn scroll_burst_needs_a_quiet_gap_before_another_swap() {
        let mut s = fixture();
        let now = Instant::now();
        for (ms, accepted) in [
            (0, true),
            (8, false),
            (150, false),
            (310, false),
            (550, true),
        ] {
            assert_eq!(
                s.accept_swap_scroll(now + Duration::from_millis(ms)),
                accepted
            );
        }
    }
}
