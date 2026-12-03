//! ZJ patch (see `vendor/README.md`): the policy behind the low-memory Metal renderer, kept free
//! of Metal / AppKit types so it can be unit-tested on any platform (the ZJ app crate includes
//! this file in its tests).
//!
//! What the low-memory mode changes, per window:
//! - two drawables instead of three (`LOW_MEMORY_DRAWABLE_COUNT`);
//! - the path intermediate texture (window-sized BGRA8, plus a memoryless MSAA texture on Apple
//!   GPUs) is allocated on the first frame that draws a path, not on every resize, and dropped
//!   after `PATH_TEXTURE_IDLE` without paths;
//! - while the window can't be seen, the drawable pool and the path textures are given back
//!   (and, when minimized or the app is hidden, the last presented frame too). A window that
//!   stays occluded for `OCCLUSION_CONTENTS_IDLE` gives the last presented frame back as well;
//! - one sprite atlas is shared by all windows instead of one per window;
//! - a visible window that has not drawn for `SPARE_DRAWABLE_IDLE` gives back the spare
//!   drawable; the presented one stays on screen (`IdleTrim`). The macOS window then also
//!   stops its display link until GPUI wakes it (`MacWindow::frame_waker`), so an idle window
//!   costs no CPU.
//!
//! `ZJ_GPU_LOWMEM=0` turns all of it off (upstream behaviour) for A/B measurements.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Environment variable that disables the low-memory mode when set to `0` / `false` / `off`.
pub const ENV: &str = "ZJ_GPU_LOWMEM";
/// `ZJ_FRAME_LOG=1`: log every presented frame and every display-link stop / wake, to find
/// what wakes an idle window (`event=frame`, `event=display_link state=…`).
pub const FRAME_LOG_ENV: &str = "ZJ_FRAME_LOG";
/// Upstream: triple buffering.
pub const UPSTREAM_DRAWABLE_COUNT: u64 = 3;
/// Double buffering. With `displaySyncEnabled` still on, a frame that takes longer than one
/// refresh makes the next `nextDrawable` wait for the display instead of queueing a third
/// frame, which keeps latency the same or lower and only lowers throughput for frames that
/// already miss vsync; an editor frame takes a few milliseconds.
pub const LOW_MEMORY_DRAWABLE_COUNT: u64 = 2;
/// How long the path textures stay allocated after the last frame that drew a path.
pub const PATH_TEXTURE_IDLE: Duration = Duration::from_secs(10);
/// How long a visible window keeps its spare drawable after its last frame. An editor sits
/// idle most of the time; the spare is a full window-sized surface (29 MB at 3456 × 2168), and
/// the next frame allocates one again.
pub const SPARE_DRAWABLE_IDLE: Duration = Duration::from_secs(3);
/// How long an occluded window keeps its last presented frame before giving that back too.
/// Being covered by other windows is often momentary, and the frame is what is on screen if
/// the window shows again in that time. After `OCCLUSION_CONTENTS_IDLE` fully covered, the
/// frame is dropped (one window-sized IOSurface, 29 MB at 3456 × 2168) and re-presented when
/// the window shows again. Minimized windows and hidden apps drop it at once.
pub const OCCLUSION_CONTENTS_IDLE: Duration = Duration::from_secs(30);

/// Whether a value of `ZJ_GPU_LOWMEM` leaves the low-memory mode on (the default).
pub fn enabled_from(value: Option<&str>) -> bool {
    !matches!(
        value
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref(),
        Some("0" | "false" | "off" | "no")
    )
}

/// Read once per process.
pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| enabled_from(std::env::var(ENV).ok().as_deref()))
}

/// Whether `ZJ_FRAME_LOG` is set (read once per process).
pub fn frame_log() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os(FRAME_LOG_ENV).is_some_and(|v| v != "0"))
}

/// Milliseconds since the first call, for the frame log.
pub fn log_clock_ms() -> u128 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis()
}

/// The drawable count for the layer.
pub fn drawable_count(low_memory: bool) -> u64 {
    if low_memory {
        LOW_MEMORY_DRAWABLE_COUNT
    } else {
        UPSTREAM_DRAWABLE_COUNT
    }
}

/// Bytes of one BGRA8 surface of `width` × `height` device pixels (a drawable, or the path
/// intermediate texture).
pub fn surface_bytes(width: i32, height: i32) -> u64 {
    width.max(0) as u64 * height.max(0) as u64 * 4
}

/// Whether the path textures have to be (re)allocated for a frame of `wanted` device pixels.
pub fn needs_path_texture(current: Option<(u64, u64)>, wanted: (i32, i32)) -> bool {
    if wanted.0 <= 0 || wanted.1 <= 0 {
        return false;
    }
    current != Some((wanted.0 as u64, wanted.1 as u64))
}

/// Tracks when the path textures were last used.
#[derive(Debug, Default)]
pub struct PathTextureClock {
    last_used: Option<Instant>,
}

impl PathTextureClock {
    pub fn used(&mut self, now: Instant) {
        self.last_used = Some(now);
    }

    /// After a frame without paths: drop the textures once they have been idle long enough.
    pub fn should_release(&self, now: Instant, allocated: bool) -> bool {
        allocated
            && self
                .last_used
                .is_none_or(|last| now.saturating_duration_since(last) >= PATH_TEXTURE_IDLE)
    }
}

/// Decides when a visible window gives back its spare drawable: once per idle period, after
/// `SPARE_DRAWABLE_IDLE` without a frame.
#[derive(Debug, Default)]
pub struct IdleTrim {
    last_frame: Option<Instant>,
    trimmed: bool,
}

impl IdleTrim {
    /// A frame was presented.
    pub fn frame(&mut self, now: Instant) {
        self.last_frame = Some(now);
        self.trimmed = false;
    }

    /// The window has been idle long enough to have given back its spare drawable.
    pub fn is_idle(&self) -> bool {
        self.trimmed
    }

    /// Called on every display-link tick; `true` once the window has been idle long enough.
    pub fn should_trim(&mut self, now: Instant) -> bool {
        let Some(last) = self.last_frame else {
            return false;
        };
        if self.trimmed || now.saturating_duration_since(last) < SPARE_DRAWABLE_IDLE {
            return false;
        }
        self.trimmed = true;
        true
    }
}

/// How much of a window's surfaces can go while it is not visible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hidden {
    /// Covered by other windows or on another Space: keep the presented frame so the window
    /// shows its old content (not a blank layer) for the moment before it redraws.
    Occluded,
    /// Minimized or the app is hidden: nothing is on screen, so the presented frame goes too.
    Gone,
}

impl Hidden {
    pub fn new(minimized: bool, app_hidden: bool) -> Self {
        if minimized || app_hidden {
            Hidden::Gone
        } else {
            Hidden::Occluded
        }
    }

    pub fn clears_contents(self) -> bool {
        self == Hidden::Gone
    }
}

/// Decides when an occluded (but not minimized or hidden) window gives its last presented
/// frame back. The window arms one one-shot check when it becomes occluded; every visibility
/// change bumps a generation, so a check armed before a visible→hidden flip does nothing. The
/// pure part only decides; the macOS window owns the actual `dispatch_after`.
#[derive(Debug, Default)]
pub struct OcclusionContents {
    generation: u64,
    since: Option<Instant>,
    cleared: bool,
}

impl OcclusionContents {
    /// The window became occluded. Returns the token to schedule the one-shot check with.
    pub fn hidden(&mut self, now: Instant) -> u64 {
        self.generation += 1;
        self.since = Some(now);
        self.cleared = false;
        self.generation
    }

    /// The window became visible, or its contents were already dropped (minimized / app
    /// hidden): a check armed earlier must leave the contents alone.
    pub fn cancel(&mut self) {
        self.generation += 1;
        self.since = None;
        self.cleared = true;
    }

    /// A check armed with `token` fired. Clears at most once per occluded period, only after
    /// `OCCLUSION_CONTENTS_IDLE` and only if the window is still not visible.
    pub fn should_clear(&mut self, token: u64, now: Instant, still_hidden: bool) -> bool {
        if !still_hidden || self.cleared || token != self.generation {
            return false;
        }
        let Some(since) = self.since else {
            return false;
        };
        if now.saturating_duration_since(since) < OCCLUSION_CONTENTS_IDLE {
            return false;
        }
        self.cleared = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_toggle() {
        assert!(enabled_from(None));
        assert!(enabled_from(Some("1")));
        assert!(enabled_from(Some("")));
        for off in ["0", "false", "OFF", " no "] {
            assert!(!enabled_from(Some(off)), "{off}");
        }
        assert_eq!(drawable_count(true), 2);
        assert_eq!(drawable_count(false), 3);
    }

    #[test]
    fn the_spare_drawable_goes_once_per_idle_period() {
        let start = Instant::now();
        let mut trim = IdleTrim::default();
        // Nothing drawn yet: nothing to give back.
        assert!(!trim.should_trim(start + SPARE_DRAWABLE_IDLE * 2));
        trim.frame(start);
        assert!(!trim.should_trim(start + SPARE_DRAWABLE_IDLE / 2));
        assert!(trim.should_trim(start + SPARE_DRAWABLE_IDLE));
        // Only once until the next frame; idle until then.
        assert!(trim.is_idle());
        assert!(!trim.should_trim(start + SPARE_DRAWABLE_IDLE * 3));
        let later = start + SPARE_DRAWABLE_IDLE * 4;
        trim.frame(later);
        assert!(!trim.is_idle());
        assert!(!trim.should_trim(later + SPARE_DRAWABLE_IDLE / 2));
        assert!(trim.should_trim(later + SPARE_DRAWABLE_IDLE));
    }

    #[test]
    fn surface_math() {
        // A full-screen 16" MacBook Pro window: 1728 × 1117 points at 2×.
        assert_eq!(surface_bytes(3456, 2234), 30_882_816);
        assert_eq!(surface_bytes(-1, 10), 0);
    }

    #[test]
    fn path_textures_follow_the_frame_size() {
        assert!(needs_path_texture(None, (800, 600)));
        assert!(!needs_path_texture(Some((800, 600)), (800, 600)));
        assert!(needs_path_texture(Some((800, 600)), (801, 600)));
        // Zero-sized textures abort in Metal.
        assert!(!needs_path_texture(None, (0, 600)));
    }

    #[test]
    fn path_textures_are_released_after_idle() {
        let start = Instant::now();
        let mut clock = PathTextureClock::default();
        assert!(!clock.should_release(start, false));
        assert!(clock.should_release(start, true));
        clock.used(start);
        assert!(!clock.should_release(start + Duration::from_secs(9), true));
        assert!(clock.should_release(start + PATH_TEXTURE_IDLE, true));
    }

    #[test]
    fn hidden_windows() {
        assert_eq!(Hidden::new(false, false), Hidden::Occluded);
        assert!(!Hidden::new(false, false).clears_contents());
        assert!(Hidden::new(true, false).clears_contents());
        assert!(Hidden::new(false, true).clears_contents());
    }

    #[test]
    fn an_occluded_frame_goes_after_the_idle_delay_but_not_earlier() {
        let start = Instant::now();
        let mut contents = OcclusionContents::default();
        let token = contents.hidden(start);
        assert!(!contents.should_clear(token, start, true));
        assert!(!contents.should_clear(token, start + OCCLUSION_CONTENTS_IDLE / 2, true));
        // Still not visible at the deadline: the frame goes, once.
        assert!(contents.should_clear(token, start + OCCLUSION_CONTENTS_IDLE, true));
        assert!(!contents.should_clear(token, start + OCCLUSION_CONTENTS_IDLE * 2, true));
    }

    #[test]
    fn a_check_fired_after_the_window_became_visible_does_nothing() {
        let start = Instant::now();
        let mut contents = OcclusionContents::default();
        let token = contents.hidden(start);
        contents.cancel();
        assert!(!contents.should_clear(token, start + OCCLUSION_CONTENTS_IDLE, true));
        // Even a stale check that reports "still hidden" must not clear: the window was
        // visible in between, so this occlusion has its own deadline.
        assert!(!contents.should_clear(token, start + OCCLUSION_CONTENTS_IDLE, false));
    }

    #[test]
    fn a_visible_hidden_flip_starts_a_fresh_deadline() {
        let mut contents = OcclusionContents::default();
        let start = Instant::now();
        let first = contents.hidden(start);
        contents.cancel();
        let second = contents.hidden(start + Duration::from_secs(10));
        assert_ne!(first, second);
        // The first timer fires 30 s after the first occlusion, too early for the second.
        assert!(!contents.should_clear(first, start + OCCLUSION_CONTENTS_IDLE, true));
        assert!(!contents.should_clear(
            second,
            start + Duration::from_secs(10) + OCCLUSION_CONTENTS_IDLE / 2,
            true
        ));
        assert!(contents.should_clear(
            second,
            start + Duration::from_secs(10) + OCCLUSION_CONTENTS_IDLE,
            true
        ));
    }

    #[test]
    fn a_visible_window_never_clears() {
        let start = Instant::now();
        let mut contents = OcclusionContents::default();
        let token = contents.hidden(start);
        assert!(!contents.should_clear(token, start + OCCLUSION_CONTENTS_IDLE, false));
    }
}
